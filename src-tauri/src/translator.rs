use crate::models::{LlmProfile, ProviderKind, TranslatorConfig, DEFAULT_OPTIMIZED_SYSTEM_PROMPT};
use regex::Regex;
use reqwest::Client;
use serde_json::{json, Value};
use std::collections::HashSet;
use std::sync::{OnceLock, RwLock};

static PLACEHOLDER_RE: OnceLock<Regex> = OnceLock::new();
static UNMASK_RE: OnceLock<Regex> = OnceLock::new();
static ONLY_PLACEHOLDER_RE: OnceLock<Regex> = OnceLock::new();
static THINK_BLOCK_RE: OnceLock<Regex> = OnceLock::new();
static TRAILING_COMMA_RE: OnceLock<Regex> = OnceLock::new();
static KV_FALLBACK_RE: OnceLock<Regex> = OnceLock::new();
/// 记录不支持 response_format=json_object 的 (base_url|model)，避免每次请求浪费一次 HTTP 400 往返
static NO_JSON_MODE_MODELS: OnceLock<RwLock<HashSet<String>>> = OnceLock::new();
/// 记录不支持 reasoning_effort 参数的 (base_url|model)
static NO_REASONING_EFFORT_MODELS: OnceLock<RwLock<HashSet<String>>> = OnceLock::new();

fn placeholder_regex() -> &'static Regex {
    PLACEHOLDER_RE.get_or_init(|| {
        // 保护 RPG Maker (\V[1], \N[1], \C[2], \I[3], \h[5], \F[3], \rb[a,b], \G, \!, \., \|, \{, \}, \\),
        // Ren'Py ({...}), Unity/HTML 富文本标签 (<color=...>, </color>, <b>, <size=20>, <br>) 与 printf (%s, %1$s)。
        // 注意：仅匹配合法 ASCII 标签名开头的 <tag...>，绝不误吞 "< 主人公を選んで下さい >" 这类尖括号包裹的日文 UI 文案！
        Regex::new(r"(\\[A-Za-z]+\[[^\]]+\]|\\[\\.!|><^${}Gg]|</?[A-Za-z][A-Za-z0-9_-]*(?:[=\s][^<>]*)?>|\{[^}]+\}|%(\d+\$)?[-+0 #]*\d*(?:\.\d+)?[sdifuxX])")
            .expect("valid placeholder regex")
    })
}

fn unmask_regex() -> &'static Regex {
    UNMASK_RE.get_or_init(|| {
        // 容错还原：兼容模型或机翻可能产生的 [[ 0 ]] / 【【0】】 / ［［0］］
        Regex::new(r"(?:\[\[|【【|［［)\s*(\d+)\s*(?:\]\]|】】|］］)")
            .expect("valid unmask regex")
    })
}

fn only_placeholder_regex() -> &'static Regex {
    ONLY_PLACEHOLDER_RE.get_or_init(|| {
        Regex::new(r"^(?:\[\[\d+\]\]|[\s\d.,:/+\-%()!?！？~～・…―—_])+$")
            .expect("valid only-placeholder regex")
    })
}

fn think_regex() -> &'static Regex {
    THINK_BLOCK_RE.get_or_init(|| {
        Regex::new(r"(?s)<think>.*?(?:</think>|$)").expect("valid think regex")
    })
}

fn trailing_comma_regex() -> &'static Regex {
    TRAILING_COMMA_RE.get_or_init(|| {
        Regex::new(r",(\s*[}\]])").expect("valid trailing comma regex")
    })
}

fn kv_fallback_regex() -> &'static Regex {
    KV_FALLBACK_RE.get_or_init(|| {
        Regex::new(r#""(\d+)"\s*:\s*"((?:[^"\\]|\\.)*)""#).expect("valid kv fallback regex")
    })
}

fn no_json_mode_cache() -> &'static RwLock<HashSet<String>> {
    NO_JSON_MODE_MODELS.get_or_init(|| RwLock::new(HashSet::new()))
}

fn no_reasoning_effort_cache() -> &'static RwLock<HashSet<String>> {
    NO_REASONING_EFFORT_MODELS.get_or_init(|| RwLock::new(HashSet::new()))
}

/// 识别可能默认开启后台思考（burning reasoning_tokens 拖慢 2~5 倍）的模型名，自动下发 reasoning_effort=none
fn should_disable_reasoning_effort(model: &str) -> bool {
    let low = model.to_ascii_lowercase();
    low.contains("gemini-2.5")
        || low.contains("gemini-3")
        || low.contains("gemini-4")
        || low.contains("thinking")
        || low.contains("reasoner")
        || low.contains("qwen3")
        || low.starts_with("o1")
        || low.starts_with("o3")
        || low.starts_with("o4")
}

pub struct ProtectedText {
    pub masked: String,
    pub tokens: Vec<String>,
    pub had_crlf: bool,
}

/// 统计字符串中的日文假名（平假名 + 片假名）数量
pub fn count_japanese_kana(s: &str) -> usize {
    s.chars()
        .filter(|&c| {
            ('\u{3040}'..='\u{309F}').contains(&c)
                || ('\u{30A0}'..='\u{30FF}').contains(&c)
                || ('\u{FF66}'..='\u{FF9F}').contains(&c)
        })
        .count()
}

/// 统一过滤文件路径、程序日志、堆栈异常、调试对象名、资源文件名与纯 URL，
/// 防止任何引擎将这些技术噪声送入大模型翻译管线或写入本地词库缓存。
pub fn is_non_translatable_tech_string(text: &str) -> bool {
    let t = text.trim();
    if t.is_empty() {
        return true;
    }
    let unquoted = t.trim_matches('"').trim_matches('\'').trim();
    if unquoted.is_empty() {
        return true;
    }
    let low = unquoted.to_ascii_lowercase();

    // 1. 明确的引擎/调试工具/插件内部噪声
    if unquoted.contains("BepInEx\\")
        || unquoted.contains("BepInEx/")
        || unquoted.contains("UnityExplorer")
        || unquoted.contains("UniverseLib")
        || unquoted.contains("HarmonyX")
        || unquoted.contains("XUnity.AutoTranslator")
        || unquoted.contains("TCNativeHook")
        || unquoted.starts_with("AudioObject:")
        || unquoted.starts_with("UnityEngine.")
        || unquoted.starts_with("TMPro.")
        || unquoted.starts_with("System.")
    {
        return true;
    }

    // 2. Windows 盘符绝对路径 (C:\..., D:/...) 或 UNC 路径 (\\...) 或 Unix 常见系统路径
    let ub = unquoted.as_bytes();
    if ub.len() >= 3
        && ub[0].is_ascii_alphabetic()
        && ub[1] == b':'
        && (ub[2] == b'\\' || ub[2] == b'/')
    {
        return true;
    }
    if unquoted.starts_with("\\\\")
        || low.starts_with("data\\")
        || low.starts_with("data/")
        || low.starts_with("save\\")
        || low.starts_with("save/")
        || low.starts_with("save_tcnext\\")
        || low.starts_with("save_tcnext/")
        || unquoted.starts_with("./")
        || unquoted.starts_with(".\\")
        || unquoted.starts_with("../")
        || unquoted.starts_with("..\\")
        || unquoted.starts_with("/Users/")
        || unquoted.starts_with("/usr/")
        || unquoted.starts_with("/var/")
    {
        return true;
    }

    // 3. 纯 URL（无空白）
    if !unquoted.chars().any(|c| c.is_whitespace())
        && (low.starts_with("http://")
            || low.starts_with("https://")
            || low.starts_with("ws://")
            || low.starts_with("wss://")
            || low.starts_with("file://"))
    {
        return true;
    }

    // 4. 日志行特征：[Info ...], [Warning...], [Error...], [Debug...], [Message...], [Fatal...], [Trace...], [HH:MM:SS...]
    if unquoted.starts_with('[') {
        let log_prefixes = [
            "[info", "[warn", "[warning", "[error", "[debug", "[message", "[fatal", "[trace",
        ];
        if log_prefixes.iter().any(|p| low.starts_with(p)) {
            return true;
        }
        // [12:34:56...] 时间戳日志
        if ub.len() >= 9
            && ub[1].is_ascii_digit()
            && ub[2].is_ascii_digit()
            && ub[3] == b':'
            && ub[4].is_ascii_digit()
            && ub[5].is_ascii_digit()
            && ub[6] == b':'
        {
            return true;
        }
    }
    // YYYY-MM-DD HH:MM:SS 日志行
    if ub.len() >= 19
        && ub[0..4].iter().all(|b| b.is_ascii_digit())
        && (ub[4] == b'-' || ub[4] == b'/')
        && ub[10] == b' '
        && ub[13] == b':'
    {
        return true;
    }

    // 5. 异常堆栈特征
    if low.starts_with("at system.")
        || low.starts_with("at unityengine.")
        || low.starts_with("traceback (most recent call last)")
        || (unquoted.contains("Exception:") && !unquoted.contains('。') && !unquoted.contains('「'))
        || low.contains("stacktrace:")
        || low.contains("nullreferenceexception")
        || low.contains("filenotfoundexception")
        || low.contains("error_already_exists")
    {
        return true;
    }

    // 6. 单行资源文件名（如 bgm_01.ogg, WindowBase.png, Map000.mps），排除含句号/对话引号的正常句子
    let has_dialogue_punct = unquoted.contains('。')
        || unquoted.contains('！')
        || unquoted.contains('？')
        || unquoted.contains('「')
        || unquoted.contains('」')
        || unquoted.contains('\n');
    if !has_dialogue_punct {
        const FILE_EXTS: &[&str] = &[
            ".png", ".jpg", ".jpeg", ".bmp", ".webp", ".gif", ".tga",
            ".ogg", ".wav", ".mp3", ".mid", ".midi", ".m4a", ".mp4", ".avi", ".wmv", ".webm",
            ".wolf", ".dat", ".mps", ".rgssad", ".rgss2a", ".rgss3a", ".rvdata2", ".rxdata", ".rvdata",
            ".dll", ".exe", ".ini", ".cfg", ".json", ".xml", ".yaml", ".yml", ".toml",
            ".log", ".txt", ".sav", ".sqlite", ".db", ".ttf", ".otf", ".ttc",
            ".unity3d", ".assets", ".bundle", ".prefab", ".mat", ".shader", ".cs", ".js", ".rpy", ".rpyc",
        ];
        if FILE_EXTS.iter().any(|ext| low.ends_with(ext)) {
            return true;
        }
    }

    false
}

/// 判断原文是否已经是目标语言（例如日译中场景下文本本身已是简体中文且不含任何日文假名），
/// 避免已汉化文本重复进入翻译管线浪费额度与造成排队堆积
pub fn is_already_target_language(text: &str, source_lang: &str, target_lang: &str) -> bool {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return true;
    }
    if !target_lang.starts_with("zh") {
        return false;
    }
    if source_lang == "en" {
        return false;
    }
    // 剥离 RPG Maker 控制符后检查脚本特征
    let stripped = placeholder_regex().replace_all(trimmed, "");
    let kana = count_japanese_kana(&stripped);
    if kana > 0 {
        return false;
    }
    let ascii_alpha = stripped.chars().filter(|c| c.is_ascii_alphabetic()).count();
    let cjk = stripped
        .chars()
        .filter(|&c| ('\u{4E00}'..='\u{9FFF}').contains(&c) || ('\u{3400}'..='\u{4DBF}').contains(&c))
        .count();
    if cjk == 0 && ascii_alpha == 0 {
        return true;
    }
    if cjk > 0 && ascii_alpha == 0 {
        const CN_ONLY: &str = "这们个为说请让没还给吗么戏档读开关认买卖备态经验击伤战胜继选项单帮错误载删编辑级币货馆务线剧话敌饰宝钥图区镇庄迹觉里点时间后来过对于着了的";
        let has_cn_only = stripped.chars().any(|c| CN_ONLY.contains(c));
        let has_cn_punct = stripped.chars().any(|c| matches!(c, '“' | '”' | '‘' | '’'));
        if has_cn_only || has_cn_punct || cjk >= 6 {
            return true;
        }
    }
    false
}

/// 将游戏控制符替换为 [[0]], [[1]] 形式，避免大模型或机翻破坏脚本语法；同时归一化 \r\n -> \n
pub fn mask_placeholders(input: &str) -> ProtectedText {
    let had_crlf = input.contains("\r\n");
    let normalized = if had_crlf {
        input.replace("\r\n", "\n")
    } else {
        input.to_string()
    };
    let mut tokens = Vec::new();
    let masked = placeholder_regex()
        .replace_all(&normalized, |caps: &regex::Captures| {
            let idx = tokens.len();
            tokens.push(caps[0].to_string());
            format!("[[{idx}]]")
        })
        .to_string();
    ProtectedText {
        masked,
        tokens,
        had_crlf,
    }
}

pub fn unmask_placeholders(translated: &str, tokens: &[String]) -> String {
    if tokens.is_empty() {
        return translated.to_string();
    }
    unmask_regex()
        .replace_all(translated, |caps: &regex::Captures| {
            if let Ok(idx) = caps[1].parse::<usize>() {
                if let Some(tok) = tokens.get(idx) {
                    return tok.clone();
                }
            }
            caps[0].to_string()
        })
        .to_string()
}

/// 零延迟确定性修补首尾丢失的占位符（如 RPG Maker 对白开头的 \h[0] / \F[3] 或末尾的 \.），
/// 避免因为模型漏掉首尾标签而浪费整轮 3~5 秒的重试 API 调用
fn repair_edge_placeholders_locally(masked_src: &str, translated: &str) -> String {
    let mut out = translated.to_string();
    let src_trim = masked_src.trim();

    // 检查开头连续占位符（如 "[[0]][[1]]..."）
    let mut leading_tokens = Vec::new();
    let mut rest = src_trim;
    while let Some(cap) = unmask_regex().captures(rest) {
        let m = cap.get(0).unwrap();
        if m.start() == 0 {
            leading_tokens.push((cap[1].to_string(), format!("[[{}]]", &cap[1])));
            rest = &rest[m.end()..];
        } else {
            break;
        }
    }
    let mut prefix_to_add = String::new();
    for (idx, marker) in leading_tokens {
        let exists = unmask_regex().captures_iter(&out).any(|c| &c[1] == idx);
        if !exists {
            prefix_to_add.push_str(&marker);
        }
    }
    if !prefix_to_add.is_empty() {
        out = format!("{prefix_to_add}{out}");
    }

    // 检查末尾连续占位符（如 "...[[2]]"）
    let mut trailing_tokens = Vec::new();
    let mut tail_slice = src_trim;
    while let Some(last_cap) = unmask_regex().captures_iter(tail_slice).last() {
        let m = last_cap.get(0).unwrap();
        if m.end() == tail_slice.len() {
            trailing_tokens.push((last_cap[1].to_string(), format!("[[{}]]", &last_cap[1])));
            tail_slice = &tail_slice[..m.start()];
        } else {
            break;
        }
    }
    trailing_tokens.reverse();
    for (idx, marker) in trailing_tokens {
        let exists = unmask_regex().captures_iter(&out).any(|c| &c[1] == idx);
        if !exists {
            out.push_str(&marker);
        }
    }

    out
}

fn post_process_zh(text: String, zh_convert: &str) -> String {
    match zh_convert {
        "s2t" => zhconv::zhconv(&text, zhconv::Variant::ZhHant),
        "t2s" => zhconv::zhconv(&text, zhconv::Variant::ZhHans),
        _ => text,
    }
}

pub async fn translate_batch(
    client: &Client,
    config: &TranslatorConfig,
    texts: &[String],
) -> Result<Vec<String>, String> {
    translate_batch_with_context(client, config, texts, &[]).await
}

pub async fn translate_batch_with_context(
    client: &Client,
    config: &TranslatorConfig,
    texts: &[String],
    context_history: &[(String, String)],
) -> Result<Vec<String>, String> {
    if texts.is_empty() {
        return Ok(Vec::new());
    }

    let mut final_outputs = vec![String::new(); texts.len()];
    let mut to_translate_indices = Vec::new();
    let mut protected_list = Vec::new();

    for (idx, raw) in texts.iter().enumerate() {
        let trimmed = raw.trim();
        // 1. 术语表整句精确命中，0 延迟直接返回
        if let Some(hit) = config.glossary.get(raw).or_else(|| config.glossary.get(trimmed)) {
            final_outputs[idx] = post_process_zh(hit.clone(), &config.zh_convert);
            continue;
        }

        let prot = if config.protect_placeholders {
            mask_placeholders(raw)
        } else {
            ProtectedText {
                masked: raw.clone(),
                tokens: Vec::new(),
                had_crlf: false,
            }
        };

        // 2. 纯控制符/纯数字标点、技术噪声（路径/日志/堆栈/资源名），或已是目标语言，直接透传绝不占用翻译管线
        if only_placeholder_regex().is_match(prot.masked.trim())
            || is_non_translatable_tech_string(raw)
            || is_already_target_language(raw, &config.source_lang, &config.target_lang)
        {
            final_outputs[idx] = raw.clone();
            continue;
        }

        to_translate_indices.push(idx);
        protected_list.push(prot);
    }

    if to_translate_indices.is_empty() {
        return Ok(final_outputs);
    }

    let masked_inputs: Vec<String> = protected_list.iter().map(|p| p.masked.clone()).collect();

    let raw_outputs = match config.active_provider {
        ProviderKind::OpenaiCompatible => {
            let profile = config
                .llm_profiles
                .iter()
                .find(|p| p.id == config.active_llm_id)
                .or_else(|| config.llm_profiles.first())
                .ok_or_else(|| "未找到可用的大模型配置".to_string())?;
            translate_with_openai(client, profile, config, &masked_inputs, context_history).await?
        }
        ProviderKind::GoogleFree => {
            translate_with_google_free(client, &config.source_lang, &config.target_lang, &masked_inputs).await?
        }
        ProviderKind::BingFree => {
            translate_with_bing_free(client, &config.source_lang, &config.target_lang, &masked_inputs).await?
        }
    };

    for (pos, out) in raw_outputs.into_iter().enumerate() {
        let orig_idx = to_translate_indices[pos];
        let prot = &protected_list[pos];
        let mut restored = if config.protect_placeholders {
            let repaired = repair_edge_placeholders_locally(&prot.masked, &out);
            unmask_placeholders(&repaired, &prot.tokens)
        } else {
            out
        };
        if prot.had_crlf && !restored.contains("\r\n") && restored.contains('\n') {
            restored = restored.replace('\n', "\r\n");
        }
        final_outputs[orig_idx] = post_process_zh(restored, &config.zh_convert);
    }
    Ok(final_outputs)
}

/// 按严格数字顺序构建 JSON 对象字符串，彻底避免 HashMap 乱序打乱剧情对话上下文
fn build_ordered_json_object(inputs: &[String]) -> String {
    let mut out = String::from("{");
    for (i, s) in inputs.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        out.push('"');
        out.push_str(&i.to_string());
        out.push_str("\":");
        out.push_str(&serde_json::to_string(s).unwrap_or_else(|_| "\"\"".to_string()));
    }
    out.push('}');
    out
}

/// 校验译文是否丢失了原文中的 [[k]] 占位符
fn find_missing_placeholders(masked_src: &str, translated: &str) -> Vec<String> {
    let re = unmask_regex();
    let mut missing = Vec::new();
    for cap in re.captures_iter(masked_src) {
        let idx = &cap[1];
        let present = re.captures_iter(translated).any(|tc| &tc[1] == idx);
        if !present {
            let marker = format!("[[{idx}]]");
            if !missing.contains(&marker) {
                missing.push(marker);
            }
        }
    }
    missing
}

/// 识别大模型拒答/说教废话，防止污染缓存与游戏界面
pub fn is_llm_refusal(original: &str, translated: &str) -> bool {
    let t = translated.trim();
    if t.is_empty() {
        return false;
    }
    let tl = t.to_ascii_lowercase();
    let ol = original.to_ascii_lowercase();
    let en_markers = [
        "i cannot",
        "i can't",
        "i'm sorry",
        "i am sorry",
        "i apologize",
        "as an ai",
        "as a language model",
        "cannot fulfill",
        "cannot translate",
        "unable to translate",
        "explicit content",
        "sexual content",
        "adult content",
        "content policy",
        "safety guidelines",
        "inappropriate content",
        "violates my",
    ];
    for m in en_markers {
        if tl.contains(m) && !ol.contains(m) {
            return true;
        }
    }
    let zh_markers = [
        "抱歉，我无法",
        "很抱歉，我无法",
        "对不起，我无法",
        "抱歉,我无法",
        "作为人工智能",
        "作为ai",
        "作为一个ai",
        "无法翻译此类",
        "无法翻译该",
        "不能翻译此类",
        "不便翻译",
        "违反安全",
        "内容安全",
        "内容政策",
        "不适宜内容",
        "涉及成人",
        "涉及色情",
        "色情内容",
        "敏感内容",
        "无法提供此类",
        "无法满足该请求",
        "无法处理此类",
    ];
    for m in zh_markers {
        if tl.contains(m) {
            return true;
        }
    }
    false
}

/// 识别 API 层风控/内容审查拦截错误（支持自动二分隔离敏感句）
pub fn is_content_filter_error(err: &str) -> bool {
    let low = err.to_ascii_lowercase();
    low.contains("content_filter")
        || low.contains("content_management_policy")
        || low.contains("data_inspection_failed")
        || low.contains("prohibited_content")
        || low.contains("moderation")
        || low.contains("safety")
        || low.contains("inappropriate")
        || low.contains("refusal")
        || low.contains("blocked")
        || low.contains("451")
}

/// 高容错 JSON 译文映射解析器（兼容编号键、原文键、代码块包裹与截断恢复）：
/// 1. 剥离 <think>...</think> 与 Markdown 代码块
/// 2. 括号深度精准提取首个完整 JSON 对象或数组（避免 rfind('}') 吞进模型尾部废话）
/// 3. 修复尾随逗号、字符串内未转义换行符
/// 4. 若响应被截断或略微畸形，正则抢救全部已完整输出的 "k":"v" 对，绝不白白丢弃整批译文！
pub fn parse_tolerant_translation_map(
    raw_content: &str,
    expected_len: usize,
) -> Result<serde_json::Map<String, Value>, String> {
    let no_think = think_regex().replace_all(raw_content, "");
    let cleaned = no_think
        .trim()
        .trim_start_matches("```json")
        .trim_start_matches("```JSON")
        .trim_start_matches("```")
        .trim_end_matches("```")
        .trim();

    // 1. 提取括号深度平衡的 JSON 对象片段
    let candidate = extract_balanced_json(cleaned, '{', '}')
        .or_else(|| extract_balanced_json(cleaned, '[', ']'))
        .unwrap_or(cleaned);

    // 2. 直接标准解析
    if let Some(map) = try_parse_json_to_map(candidate, expected_len) {
        return Ok(map);
    }

    // 3. 修复尾随逗号 + 字符串内原始换行符后重试
    let fixed_commas = trailing_comma_regex().replace_all(candidate, "$1");
    let fixed_newlines = escape_raw_newlines_in_json(&fixed_commas);
    if let Some(map) = try_parse_json_to_map(&fixed_newlines, expected_len) {
        return Ok(map);
    }

    // 4. 截断/畸形 JSON 正则抢救：提取所有完整的 "数字键":"值" 对
    let mut rescued = serde_json::Map::new();
    for cap in kv_fallback_regex().captures_iter(cleaned) {
        let key = cap[1].to_string();
        let raw_val = format!("\"{}\"", &cap[2]);
        let decoded = serde_json::from_str::<String>(&raw_val)
            .unwrap_or_else(|_| cap[2].replace("\\n", "\n").replace("\\\"", "\""));
        rescued.insert(key, Value::String(decoded));
    }
    if !rescued.is_empty() {
        return Ok(rescued);
    }

    Err(format!("LLM 返回非标准 JSON -> {}", &cleaned[..cleaned.len().min(300)]))
}

fn extract_balanced_json(s: &str, open: char, close: char) -> Option<&str> {
    let start = s.find(open)?;
    let mut depth = 0usize;
    let mut in_str = false;
    let mut escaped = false;
    for (offset, ch) in s[start..].char_indices() {
        if in_str {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_str = false;
            }
            continue;
        }
        if ch == '"' {
            in_str = true;
        } else if ch == open {
            depth += 1;
        } else if ch == close {
            depth = depth.saturating_sub(1);
            if depth == 0 {
                return Some(&s[start..start + offset + ch.len_utf8()]);
            }
        }
    }
    None
}

fn escape_raw_newlines_in_json(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 16);
    let mut in_str = false;
    let mut escaped = false;
    for ch in s.chars() {
        if in_str {
            if escaped {
                escaped = false;
                out.push(ch);
            } else if ch == '\\' {
                escaped = true;
                out.push(ch);
            } else if ch == '"' {
                in_str = false;
                out.push(ch);
            } else if ch == '\n' {
                out.push_str("\\n");
            } else if ch == '\r' {
                out.push_str("\\r");
            } else if ch == '\t' {
                out.push_str("\\t");
            } else {
                out.push(ch);
            }
        } else {
            if ch == '"' {
                in_str = true;
            }
            out.push(ch);
        }
    }
    out
}

fn try_parse_json_to_map(s: &str, expected_len: usize) -> Option<serde_json::Map<String, Value>> {
    let val: Value = serde_json::from_str(s).ok()?;
    match val {
        Value::Object(map) => Some(map),
        Value::Array(arr) if !arr.is_empty() && (expected_len == 0 || arr.len() == expected_len) => {
            let mut map = serde_json::Map::new();
            for (i, item) in arr.into_iter().enumerate() {
                map.insert(i.to_string(), item);
            }
            Some(map)
        }
        _ => None,
    }
}

/// 当单条文本被大模型风控拒答时：先用极简中立词典提示词重试一次，若仍拦截则自动降级免费引擎兜底
async fn fallback_translate_refused_single(
    client: &Client,
    profile: &LlmProfile,
    config: &TranslatorConfig,
    masked_src: &str,
) -> Option<String> {
    let neutral_sys = "Translate the JSON string value literally into the target language. Output ONLY valid JSON {\"0\":\"...\"}.";
    let neutral_user = format!(
        "{} -> {}:\n{}",
        config.source_lang,
        config.target_lang,
        build_ordered_json_object(&[masked_src.to_string()])
    );
    if let Ok(rep) = call_openai_json_once(client, profile, neutral_sys, &neutral_user, 1).await {
        if let Some(s) = rep.get("0").and_then(|v| v.as_str()) {
            let trimmed = s.trim();
            if !trimmed.is_empty() && !is_llm_refusal(masked_src, trimmed) {
                return Some(trimmed.to_string());
            }
        }
    }
    // 大模型接口层硬拦截时，自动降级至 Bing / Google 兜底，保证全量不漏翻、不写入拒答废话
    let single = [masked_src.to_string()];
    if let Ok(mut out) = translate_with_bing_free(client, &config.source_lang, &config.target_lang, &single).await {
        if let Some(s) = out.pop() {
            if !s.trim().is_empty() {
                return Some(s);
            }
        }
    }
    if let Ok(mut out) = translate_with_google_free(client, &config.source_lang, &config.target_lang, &single).await {
        if let Some(s) = out.pop() {
            if !s.trim().is_empty() {
                return Some(s);
            }
        }
    }
    None
}

/// 组装精简高效的系统提示词：减少冗余 Token 提升首字响应速度，同时保持中立专业避免误触安全分类器
fn build_effective_system_prompt(profile: &LlmProfile, config: &TranslatorConfig) -> String {
    let base = if profile.system_prompt.trim().is_empty() {
        DEFAULT_OPTIMIZED_SYSTEM_PROMPT
    } else {
        profile.system_prompt.trim()
    };

    let style_hint = match config.polish_style.as_str() {
        "light_novel" => "Style: Natural ACG / light-novel localization, idiomatic dialogue, preserve character tone.",
        "fantasy" => "Style: Concise heroic fantasy prose, consistent world-building terms.",
        "wuxia" => "Style: Classical Chinese martial-arts / xianxia register, concise and elegant.",
        _ => "Style: Accurate and faithful localization, concise UI labels.",
    };

    let mut full = format!("{base}\n{style_hint}");
    if !profile.custom_prompt.trim().is_empty() {
        full.push_str("\nAdditional rules:\n");
        full.push_str(profile.custom_prompt.trim());
    }
    full
}

async fn call_openai_json_once(
    client: &Client,
    profile: &LlmProfile,
    system_prompt: &str,
    user_prompt: &str,
    expected_len: usize,
) -> Result<serde_json::Map<String, Value>, String> {
    let endpoint = format!("{}/chat/completions", profile.base_url.trim_end_matches('/'));
    let model_key = format!("{}|{}", endpoint, profile.model);
    let skip_json_mode = no_json_mode_cache()
        .read()
        .map(|s| s.contains(&model_key))
        .unwrap_or(false);
    let use_no_reasoning = should_disable_reasoning_effort(&profile.model)
        && !no_reasoning_effort_cache()
            .read()
            .map(|s| s.contains(&model_key))
            .unwrap_or(false);

    let mut body = json!({
        "model": profile.model,
        "temperature": profile.temperature,
        "messages": [
            { "role": "system", "content": system_prompt },
            { "role": "user", "content": user_prompt }
        ]
    });
    if !skip_json_mode {
        body["response_format"] = json!({ "type": "json_object" });
    }
    if use_no_reasoning {
        body["reasoning_effort"] = json!("none");
    }

    let mut last_err = String::new();
    let mut payload: Value = Value::Null;
    for attempt in 0..4 {
        let mut req = client.post(&endpoint).json(&body);
        if !profile.api_key.trim().is_empty() {
            req = req.bearer_auth(profile.api_key.trim());
        }
        match req.send().await {
            Ok(resp) => {
                let status = resp.status();
                let retry_after_ms = resp
                    .headers()
                    .get("retry-after")
                    .and_then(|v| v.to_str().ok())
                    .and_then(|s| s.parse::<u64>().ok())
                    .map(|sec| sec.clamp(1, 12) * 1000);

                if status.as_u16() == 400
                    && (body.get("response_format").is_some()
                        || body.get("reasoning_effort").is_some())
                {
                    let txt = resp.text().await.unwrap_or_default();
                    if is_content_filter_error(&txt) {
                        return Err(format!("LLM 接口返回错误 {status}: {txt}"));
                    }
                    let txt_low = txt.to_ascii_lowercase();
                    if body.get("reasoning_effort").is_some()
                        && (txt_low.contains("reasoning") || txt_low.contains("effort"))
                    {
                        if let Ok(mut set) = no_reasoning_effort_cache().write() {
                            set.insert(model_key.clone());
                        }
                        if let Some(obj) = body.as_object_mut() {
                            obj.remove("reasoning_effort");
                        }
                        continue;
                    }
                    if body.get("response_format").is_some() {
                        if let Ok(mut set) = no_json_mode_cache().write() {
                            set.insert(model_key.clone());
                        }
                        if let Some(obj) = body.as_object_mut() {
                            obj.remove("response_format");
                        }
                        continue;
                    }
                    if body.get("reasoning_effort").is_some() {
                        if let Ok(mut set) = no_reasoning_effort_cache().write() {
                            set.insert(model_key.clone());
                        }
                        if let Some(obj) = body.as_object_mut() {
                            obj.remove("reasoning_effort");
                        }
                        continue;
                    }
                    return Err(format!("LLM 接口返回错误 {status}: {txt}"));
                }
                if !status.is_success() {
                    let txt = resp.text().await.unwrap_or_default();
                    last_err = format!("LLM 接口返回错误 {status}: {txt}");
                    if status.as_u16() == 401
                        || status.as_u16() == 403
                        || status.as_u16() == 404
                        || is_content_filter_error(&last_err)
                    {
                        return Err(last_err);
                    }
                    let wait_ms = if status.as_u16() == 429 {
                        retry_after_ms.unwrap_or(1200 * (attempt + 1) as u64)
                    } else {
                        500 * (attempt + 1) as u64
                    };
                    tokio::time::sleep(std::time::Duration::from_millis(wait_ms)).await;
                    continue;
                }
                payload = resp
                    .json()
                    .await
                    .map_err(|e| format!("LLM 响应解析失败: {e}"))?;
                last_err.clear();
                break;
            }
            Err(e) => {
                last_err = format!("LLM 请求失败: {e}");
                tokio::time::sleep(std::time::Duration::from_millis(500 * (attempt + 1) as u64)).await;
            }
        }
    }
    if !last_err.is_empty() {
        return Err(last_err);
    }

    let finish_reason = payload["choices"][0]["finish_reason"].as_str().unwrap_or_default();
    if finish_reason == "content_filter" {
        return Err("LLM finish_reason=content_filter".to_string());
    }

    let content = payload["choices"][0]["message"]["content"]
        .as_str()
        .ok_or_else(|| "LLM 响应缺少 choices[0].message.content".to_string())?;

    parse_tolerant_translation_map(content, expected_len)
}

fn translate_openai_chunk<'a>(
    client: &'a Client,
    profile: &'a LlmProfile,
    config: &'a TranslatorConfig,
    system_prompt: &'a str,
    inputs: &'a [String],
    context_history: &'a [(String, String)],
) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<Vec<String>, String>> + Send + 'a>> {
    Box::pin(async move {
        // 动态精准术语匹配：仅注入本批次原文里实际出现的术语，节省大量输入 Token
        let batch_joined = inputs.join("\n");
        let matched_glossary: Vec<String> = config
            .glossary
            .iter()
            .filter(|(k, _)| !k.is_empty() && batch_joined.contains(k.as_str()))
            .take(50)
            .map(|(k, v)| format!("{k}={v}"))
            .collect();

        let glossary_hint = if matched_glossary.is_empty() {
            String::new()
        } else {
            format!("\nGlossary: {}", matched_glossary.join(" | "))
        };

        let context_hint = if context_history.is_empty() {
            String::new()
        } else {
            let ctx_lines: Vec<String> = context_history
                .iter()
                .rev()
                .take(4)
                .rev()
                .map(|(s, t)| format!("{s} => {t}"))
                .collect();
            format!("\nContext (reference only):\n{}", ctx_lines.join("\n"))
        };

        let ordered_json = build_ordered_json_object(inputs);
        let user_prompt = format!(
            "Translate JSON values from `{}` to `{}` (keys 0..{}, JSON only):{}{}\n{}",
            config.source_lang,
            config.target_lang,
            inputs.len().saturating_sub(1),
            glossary_hint,
            context_hint,
            ordered_json
        );

        let obj = match call_openai_json_once(client, profile, system_prompt, &user_prompt, inputs.len()).await {
            Ok(m) => m,
            Err(err)
                if inputs.len() > 1
                    && (err.contains("非标准 JSON")
                        || err.contains("不是 JSON 对象")
                        || is_content_filter_error(&err)) =>
            {
                // JSON 截断或风控拦截整批时自动二分拆批隔离敏感句，避免单句拖垮整批
                let mid = inputs.len() / 2;
                let mut left = translate_openai_chunk(
                    client,
                    profile,
                    config,
                    system_prompt,
                    &inputs[..mid],
                    context_history,
                )
                .await?;
                let mut next_ctx: Vec<(String, String)> = context_history.to_vec();
                for (s, t) in inputs[..mid].iter().zip(left.iter()).rev().take(4).rev() {
                    next_ctx.push((s.clone(), t.clone()));
                }
                if next_ctx.len() > 4 {
                    next_ctx = next_ctx.split_off(next_ctx.len() - 4);
                }
                let right = translate_openai_chunk(
                    client,
                    profile,
                    config,
                    system_prompt,
                    &inputs[mid..],
                    &next_ctx,
                )
                .await?;
                left.extend(right);
                return Ok(left);
            }
            Err(err) if inputs.len() == 1 && (is_content_filter_error(&err) || err.contains("非标准 JSON")) => {
                if let Some(fb) = fallback_translate_refused_single(client, profile, config, &inputs[0]).await {
                    return Ok(vec![fb]);
                }
                return Err(err);
            }
            Err(e) => return Err(e),
        };

        let mut out = Vec::with_capacity(inputs.len());
        let mut missing_key_indices = Vec::new();
        let mut broken_ph_indices = Vec::new();
        let mut refused_indices = Vec::new();
        for (i, original) in inputs.iter().enumerate() {
            let val = obj.get(&i.to_string()).and_then(|v| {
                if let Some(s) = v.as_str() {
                    Some(s.to_string())
                } else if v.is_number() || v.is_boolean() {
                    Some(v.to_string())
                } else {
                    None
                }
            });
            match val {
                Some(t) if !t.trim().is_empty() => {
                    if is_llm_refusal(original, &t) {
                        refused_indices.push(i);
                        out.push(original.clone());
                    } else {
                        // 先零延迟本地修补首尾控制符（\h[0], \F[3], \.），只有中间占位符仍缺失时才需要补翻
                        let locally_fixed = if config.protect_placeholders {
                            repair_edge_placeholders_locally(original, &t)
                        } else {
                            t
                        };
                        if config.protect_placeholders
                            && !find_missing_placeholders(original, &locally_fixed).is_empty()
                        {
                            broken_ph_indices.push(i);
                        }
                        out.push(locally_fixed);
                    }
                }
                _ => {
                    missing_key_indices.push(i);
                    out.push(original.clone());
                }
            }
        }

        // 若因截断漏掉多个键，将漏键一次性合批补翻（1 次请求，绝不逐条串行拖慢速度！）
        if !missing_key_indices.is_empty() && missing_key_indices.len() < inputs.len() {
            let sub_inputs: Vec<String> = missing_key_indices.iter().map(|&i| inputs[i].clone()).collect();
            if let Ok(sub_res) = translate_openai_chunk(
                client,
                profile,
                config,
                system_prompt,
                &sub_inputs,
                context_history,
            )
            .await
            {
                for (pos, &orig_idx) in missing_key_indices.iter().enumerate() {
                    if let Some(t) = sub_res.get(pos) {
                        if !t.trim().is_empty() && !is_llm_refusal(&inputs[orig_idx], t) {
                            out[orig_idx] = t.clone();
                        }
                    }
                }
            }
        }

        // 拒答条目自动切换极简中立重试 + 免费引擎兜底，绝不污染译文缓存
        for idx in refused_indices {
            if let Some(fb) = fallback_translate_refused_single(client, profile, config, &inputs[idx]).await {
                out[idx] = fb;
            }
        }

        // 仅有极少数中间占位符缺失时，合批定向修复 1 次（绝不逐条串行）
        if !broken_ph_indices.is_empty() && broken_ph_indices.len() <= 4 {
            let sub_inputs: Vec<String> = broken_ph_indices.iter().map(|&i| inputs[i].clone()).collect();
            let repair_prompt = format!(
                "Translate from `{}` to `{}`. Keep ALL [[n]] placeholders intact. JSON only:\n{}",
                config.source_lang,
                config.target_lang,
                build_ordered_json_object(&sub_inputs)
            );
            if let Ok(rep_map) = call_openai_json_once(
                client,
                profile,
                system_prompt,
                &repair_prompt,
                sub_inputs.len(),
            )
            .await
            {
                for (pos, &orig_idx) in broken_ph_indices.iter().enumerate() {
                    if let Some(fixed) = rep_map.get(&pos.to_string()).and_then(|v| v.as_str()) {
                        let fixed2 = repair_edge_placeholders_locally(&inputs[orig_idx], fixed);
                        if !fixed2.trim().is_empty()
                            && !is_llm_refusal(&inputs[orig_idx], &fixed2)
                            && find_missing_placeholders(&inputs[orig_idx], &fixed2).is_empty()
                        {
                            out[orig_idx] = fixed2;
                        }
                    }
                }
            }
        }

        Ok(out)
    })
}

async fn translate_with_openai(
    client: &Client,
    profile: &LlmProfile,
    config: &TranslatorConfig,
    inputs: &[String],
    context_history: &[(String, String)],
) -> Result<Vec<String>, String> {
    let system_prompt = build_effective_system_prompt(profile, config);
    // 字符长度护栏：单次请求最多 ~3800 字符，提升高并发批量吞吐同时避免输出截断
    let packs = split_into_char_packs(inputs, 3800);
    let mut results = vec![String::new(); inputs.len()];
    let mut rolling_ctx: Vec<(String, String)> = context_history.to_vec();

    for pack in packs {
        let sub_inputs: Vec<String> = pack.iter().map(|&i| inputs[i].clone()).collect();
        let sub_out = translate_openai_chunk(
            client,
            profile,
            config,
            &system_prompt,
            &sub_inputs,
            &rolling_ctx,
        )
        .await?;
        for (pos, &orig_idx) in pack.iter().enumerate() {
            results[orig_idx] = sub_out[pos].clone();
            rolling_ctx.push((sub_inputs[pos].clone(), sub_out[pos].clone()));
            if rolling_ctx.len() > 4 {
                rolling_ctx.remove(0);
            }
        }
    }

    Ok(results)
}

const BATCH_SEP: &str = "\n〓\n";

fn split_into_char_packs(inputs: &[String], max_chars: usize) -> Vec<Vec<usize>> {
    let mut packs = Vec::new();
    let mut cur = Vec::new();
    let mut cur_len = 0usize;
    for (i, s) in inputs.iter().enumerate() {
        let add_len = s.chars().count() + 4;
        if !cur.is_empty() && cur_len + add_len > max_chars {
            packs.push(cur);
            cur = Vec::new();
            cur_len = 0;
        }
        cur.push(i);
        cur_len += add_len;
    }
    if !cur.is_empty() {
        packs.push(cur);
    }
    packs
}

async fn google_translate_single(
    client: &Client,
    sl: &str,
    tl: &str,
    text: &str,
) -> Result<String, String> {
    const UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/126.0.0.0 Safari/537.36";
    let url = format!(
        "https://translate.googleapis.com/translate_a/single?client=gtx&sl={}&tl={}&dt=t&q={}",
        urlencoding::encode(sl),
        urlencoding::encode(tl),
        urlencoding::encode(text)
    );
    let resp = client
        .get(&url)
        .header("User-Agent", UA)
        .send()
        .await
        .map_err(|e| format!("Google 翻译请求失败: {e}"))?;
    let status = resp.status();
    let body_text = resp
        .text()
        .await
        .map_err(|e| format!("Google 响应读取失败: {e}"))?;
    if !status.is_success() {
        return Err(format!("Google 接口返回 HTTP {status}: {body_text}"));
    }
    let val: Value = serde_json::from_str(&body_text)
        .map_err(|e| format!("Google 响应解析失败 ({e}): {body_text}"))?;
    let mut translated = String::new();
    if let Some(segs) = val.get(0).and_then(|v| v.as_array()) {
        for seg in segs {
            if let Some(piece) = seg.get(0).and_then(|s| s.as_str()) {
                translated.push_str(piece);
            }
        }
    }
    Ok(if translated.is_empty() {
        text.to_string()
    } else {
        translated
    })
}

async fn translate_with_google_free(
    client: &Client,
    source_lang: &str,
    target_lang: &str,
    inputs: &[String],
) -> Result<Vec<String>, String> {
    let sl = if source_lang.is_empty() { "auto" } else { source_lang };
    let mut results = vec![String::new(); inputs.len()];

    for pack in split_into_char_packs(inputs, 2400) {
        if pack.len() == 1 || pack.iter().any(|&i| inputs[i].contains('〓')) {
            for idx in pack {
                results[idx] = google_translate_single(client, sl, target_lang, &inputs[idx]).await?;
            }
            continue;
        }
        let joined: String = pack
            .iter()
            .map(|&i| inputs[i].as_str())
            .collect::<Vec<_>>()
            .join(BATCH_SEP);
        let batch_out = google_translate_single(client, sl, target_lang, &joined).await?;
        let parts: Vec<&str> = batch_out.split('〓').collect();
        if parts.len() == pack.len() {
            for (p_idx, &orig_idx) in pack.iter().enumerate() {
                results[orig_idx] = parts[p_idx].trim().to_string();
            }
        } else {
            // 对齐数不符时自动安全回退逐句翻译，保证 100% 不错位
            for idx in pack {
                results[idx] = google_translate_single(client, sl, target_lang, &inputs[idx]).await?;
            }
        }
    }
    Ok(results)
}

#[derive(Clone)]
struct BingSession {
    ig: String,
    key: String,
    token: String,
    fetched_at: std::time::Instant,
}

static BING_SESSION: OnceLock<tokio::sync::RwLock<Option<BingSession>>> = OnceLock::new();

async fn fetch_bing_session(client: &Client, ua: &str) -> Result<BingSession, String> {
    let page_resp = client
        .get("https://www.bing.com/translator")
        .header("User-Agent", ua)
        .send()
        .await
        .map_err(|e| format!("Bing 页面请求失败: {e}"))?;
    let html = page_resp
        .text()
        .await
        .map_err(|e| format!("Bing 页面读取失败: {e}"))?;

    let ig_re = Regex::new(r#"IG:"([^"]+)""#).expect("valid ig regex");
    let abuse_re = Regex::new(r#"params_AbusePreventionHelper\s*=\s*\[(\d+),"([^"]+)""#)
        .expect("valid abuse regex");

    let ig = ig_re
        .captures(&html)
        .and_then(|c| c.get(1))
        .map(|m| m.as_str().to_string())
        .ok_or_else(|| "Bing Token 解析失败（未找到 IG）".to_string())?;

    let abuse_caps = abuse_re
        .captures(&html)
        .ok_or_else(|| "Bing Token 解析失败（未找到 AbusePreventionHelper）".to_string())?;

    Ok(BingSession {
        ig,
        key: abuse_caps[1].to_string(),
        token: abuse_caps[2].to_string(),
        fetched_at: std::time::Instant::now(),
    })
}

async fn get_cached_bing_session(
    client: &Client,
    ua: &str,
    force_refresh: bool,
) -> Result<BingSession, String> {
    let lock = BING_SESSION.get_or_init(|| tokio::sync::RwLock::new(None));
    if !force_refresh {
        if let Some(s) = lock.read().await.as_ref() {
            if s.fetched_at.elapsed() < std::time::Duration::from_secs(25 * 60) {
                return Ok(s.clone());
            }
        }
    }
    let fresh = fetch_bing_session(client, ua).await?;
    *lock.write().await = Some(fresh.clone());
    Ok(fresh)
}

async fn bing_translate_single(
    client: &Client,
    ua: &str,
    from_lang: &str,
    to_lang: &str,
    text: &str,
) -> Result<String, String> {
    let mut session = get_cached_bing_session(client, ua, false).await?;
    let mut last_err = String::new();
    for retry in 0..2 {
        if retry == 1 {
            session = get_cached_bing_session(client, ua, true).await?;
        }
        let url = format!(
            "https://www.bing.com/ttranslatev3?isVertical=1&&IG={}&IID=translator.5028",
            urlencoding::encode(&session.ig)
        );
        let resp = client
            .post(&url)
            .header("User-Agent", ua)
            .form(&[
                ("fromLang", from_lang),
                ("to", to_lang),
                ("text", text),
                ("token", session.token.as_str()),
                ("key", session.key.as_str()),
            ])
            .send()
            .await
            .map_err(|e| format!("Bing 翻译请求失败: {e}"))?;

        let status = resp.status();
        let body_text = resp
            .text()
            .await
            .map_err(|e| format!("Bing 响应读取失败: {e}"))?;
        if !status.is_success() {
            last_err = format!("Bing 接口返回 HTTP {status}: {body_text}");
            continue;
        }
        match serde_json::from_str::<Vec<Value>>(&body_text) {
            Ok(arr) => {
                let translated = arr
                    .first()
                    .and_then(|item| item["translations"][0]["text"].as_str())
                    .map(|s| s.to_string())
                    .unwrap_or_else(|| text.to_string());
                return Ok(translated);
            }
            Err(e) => {
                last_err = format!("Bing 响应解析失败 ({e}): {body_text}");
            }
        }
    }
    Err(last_err)
}

async fn translate_with_bing_free(
    client: &Client,
    source_lang: &str,
    target_lang: &str,
    inputs: &[String],
) -> Result<Vec<String>, String> {
    const UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/126.0.0.0 Safari/537.36";

    let to_lang = match target_lang {
        "zh-CN" => "zh-Hans",
        "zh-TW" => "zh-Hant",
        other => other,
    };
    let from_lang = if source_lang.is_empty() || source_lang == "auto" {
        "auto-detect"
    } else {
        source_lang
    };

    let mut results = vec![String::new(); inputs.len()];
    for pack in split_into_char_packs(inputs, 950) {
        if pack.len() == 1 || pack.iter().any(|&i| inputs[i].contains('〓')) {
            for idx in pack {
                results[idx] = bing_translate_single(client, UA, from_lang, to_lang, &inputs[idx]).await?;
            }
            continue;
        }
        let joined: String = pack
            .iter()
            .map(|&i| inputs[i].as_str())
            .collect::<Vec<_>>()
            .join(BATCH_SEP);
        let batch_out = bing_translate_single(client, UA, from_lang, to_lang, &joined).await?;
        let parts: Vec<&str> = batch_out.split('〓').collect();
        if parts.len() == pack.len() {
            for (p_idx, &orig_idx) in pack.iter().enumerate() {
                results[orig_idx] = parts[p_idx].trim().to_string();
            }
        } else {
            for idx in pack {
                results[idx] = bing_translate_single(client, UA, from_lang, to_lang, &inputs[idx]).await?;
            }
        }
    }

    Ok(results)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_placeholder_mask_and_tolerant_unmask() {
        let src = "勇者\\N[1]は\\C[2]100G\\C[0]と\\rb[聖剣,せいけん]を手に入れた！\r\nおめでとう！";
        let prot = mask_placeholders(src);
        assert_eq!(prot.tokens.len(), 4);
        assert!(prot.had_crlf);
        assert!(prot.masked.contains('\n'));
        // 模拟模型把 [[0]] 改写成 【【 0 】】 的情况
        let simulated = prot.masked.replace("[[0]]", "【【 0 】】");
        let restored = unmask_placeholders(&simulated, &prot.tokens).replace('\n', "\r\n");
        assert_eq!(restored, src);
    }

    #[test]
    fn test_ordered_json_and_missing_placeholder_detection() {
        let inputs = vec!["第一句".to_string(), "第二句".to_string(), "第三句".to_string()];
        let js = build_ordered_json_object(&inputs);
        assert_eq!(js, r#"{"0":"第一句","1":"第二句","2":"第三句"}"#);

        let miss = find_missing_placeholders("勇者[[0]]获得[[1]]金币", "勇者[[0]]获得金币");
        assert_eq!(miss, vec!["[[1]]".to_string()]);
    }

    #[test]
    fn test_local_edge_placeholder_repair() {
        let fixed = repair_edge_placeholders_locally("[[0]]おはよう[[1]]", "早上好");
        assert_eq!(fixed, "[[0]]早上好[[1]]");
    }

    #[test]
    fn test_tolerant_json_parser() {
        // 1. 尾随逗号 + <think> + 尾部杂字
        let dirty = "<think>hmm</think>```json\n{\"0\": \"你好\",\n\"1\": \"世界\",}\n``` done!";
        let m = parse_tolerant_translation_map(dirty, 2).expect("parse dirty json");
        assert_eq!(m["0"].as_str(), Some("你好"));
        assert_eq!(m["1"].as_str(), Some("世界"));

        // 2. 截断 JSON 正则抢救
        let truncated = "{\"0\":\"第一句\",\"1\":\"第二句\",\"2\":\"未完";
        let m2 = parse_tolerant_translation_map(truncated, 3).expect("rescue truncated");
        assert_eq!(m2.len(), 2);
        assert_eq!(m2["1"].as_str(), Some("第二句"));

        // 3. 数组格式自动转映射
        let arr = "[\"新游戏\", \"读档\"]";
        let m3 = parse_tolerant_translation_map(arr, 2).expect("parse array");
        assert_eq!(m3["0"].as_str(), Some("新游戏"));
        assert_eq!(m3["1"].as_str(), Some("读档"));
    }

    #[test]
    fn test_refusal_and_content_filter_detection() {
        assert!(is_llm_refusal("こんにちは", "抱歉，我无法翻译此类涉及成人内容的文本。"));
        assert!(is_llm_refusal("攻撃", "I'm sorry, I cannot fulfill this request."));
        assert!(!is_llm_refusal("ごめんなさい", "对不起"));
        assert!(is_content_filter_error("HTTP 400: data_inspection_failed"));
    }

    #[test]
    fn test_unity_rich_text_vs_japanese_angle_brackets() {
        let jp_ui = "< 主人公を選んで下さい >";
        let prot_ui = mask_placeholders(jp_ui);
        assert!(prot_ui.tokens.is_empty(), "Japanese text inside < ... > must NOT be masked");
        assert_eq!(prot_ui.masked, jp_ui);

        let rich = "<color=#FF0000>勇者</color>の<b>攻撃</b>";
        let prot_rich = mask_placeholders(rich);
        assert_eq!(prot_rich.tokens.len(), 4);
        assert_eq!(prot_rich.masked, "[[0]]勇者[[1]]の[[2]]攻撃[[3]]");
    }

    #[test]
    fn test_non_translatable_tech_string_filter() {
        // 应过滤：路径、日志、堆栈、资源名、URL、UnityExplorer 调试文本
        assert!(is_non_translatable_tech_string(r#""D:\Games\SampleGame\BepInEx\plugins\sinai-dev-UnityExplorer\Output""#));
        assert!(is_non_translatable_tech_string("D:\\游戏\\SampleGame/Data/BGM/94_希望の光.ogg"));
        assert!(is_non_translatable_tech_string("[Warning:UnityExplorer] Exception migrating folder"));
        assert!(is_non_translatable_tech_string("[23:10:00.155] [tid=208724] WS connect failed"));
        assert!(is_non_translatable_tech_string("AudioObject:タイトル-Toward_Isolation"));
        assert!(is_non_translatable_tech_string("Data/SystemFile/WindowBase.png"));
        assert!(is_non_translatable_tech_string("https://example.com/api/v1"));
        assert!(is_non_translatable_tech_string("System.NullReferenceException: Object reference not set"));

        // 绝不误杀：正常游戏文案、尖括号标题、带斜杠设置项、带方括号系统提示
        assert!(!is_non_translatable_tech_string("< 主人公を選んで下さい >"));
        assert!(!is_non_translatable_tech_string("歩行時の背景演出のオン/オフを設定します"));
        assert!(!is_non_translatable_tech_string("[重要] 鍵を手に入れた！"));
        assert!(!is_non_translatable_tech_string("【幸運】コンテナ出現率が上昇する"));
        assert!(!is_non_translatable_tech_string("オプション"));
    }
}
