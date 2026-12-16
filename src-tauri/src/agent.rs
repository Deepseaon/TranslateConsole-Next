use crate::models::{LlmProfile, ProviderKind, TranslatorConfig};
use crate::translator::{
    count_japanese_kana, is_already_target_language, is_llm_refusal, mask_placeholders,
    parse_tolerant_translation_map, translate_batch, unmask_placeholders,
};
use regex::Regex;
use reqwest::Client;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;
use tokio::sync::Notify;

/// 解析润色 / 审校 / 术语勘探 Agent 实际使用的配置（若用户指定了独立的 polish_llm_id，优先使用该模型配置）
pub fn resolve_agent_config(config: &TranslatorConfig) -> TranslatorConfig {
    let pid = config.polish_llm_id.trim();
    if !pid.is_empty() && config.llm_profiles.iter().any(|p| p.id == pid) {
        let mut cloned = config.clone();
        cloned.active_provider = ProviderKind::OpenaiCompatible;
        cloned.active_llm_id = pid.to_string();
        return cloned;
    }
    config.clone()
}

pub fn resolve_agent_profile(config: &TranslatorConfig) -> Result<LlmProfile, String> {
    let eff = resolve_agent_config(config);
    if !matches!(eff.active_provider, ProviderKind::OpenaiCompatible) {
        return Err("该 Agent 功能需要大模型支持：请切换到「OpenAI 兼容大模型」，或在设置中单独指定「润色/审校专用模型」".to_string());
    }
    eff.llm_profiles
        .iter()
        .find(|p| p.id == eff.active_llm_id)
        .or_else(|| eff.llm_profiles.first())
        .cloned()
        .ok_or_else(|| "未找到可用的大模型配置".to_string())
}

static KATAKANA_TERM_RE: OnceLock<Regex> = OnceLock::new();

fn katakana_term_regex() -> &'static Regex {
    KATAKANA_TERM_RE.get_or_init(|| {
        Regex::new(r"[ァ-ヶー・]{3,16}").expect("valid katakana term regex")
    })
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GlossaryExtractResult {
    pub glossary: HashMap<String, String>,
    pub notes: String,
    pub candidate_count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuditIssue {
    pub source: String,
    pub translated: String,
    pub kind: String,
    pub detail: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuditSummary {
    pub total_checked: usize,
    pub total_issues: usize,
    pub kana_count: usize,
    pub glossary_count: usize,
    pub placeholder_count: usize,
    pub refusal_count: usize,
    pub issues: Vec<AuditIssue>,
}

/// 勘探 Agent（Phase 1）：毫秒级抽取高频片假名专有名词 + 数据库短词条，仅用 1 次 LLM 调用构建本游戏统一术语表与世界观备注（支持即时手动停止）
pub async fn run_glossary_extraction_agent(
    http: &Client,
    config: &TranslatorConfig,
    texts: &[String],
    cancel: &AtomicBool,
    cancel_notify: &Notify,
) -> Result<GlossaryExtractResult, String> {
    if cancel.load(Ordering::Relaxed) {
        return Err("CANCELLED".to_string());
    }
    if texts.is_empty() {
        return Err("请先执行「扫描全量文本」或加载缓存词条后再提取术语表".to_string());
    }
    let profile = resolve_agent_profile(config)?;

    // 1. 统计全量文本中高频片假名专有名词（人名/地名/组织/魔物/技能名）
    let mut freq: HashMap<String, usize> = HashMap::new();
    for s in texts {
        for m in katakana_term_regex().find_iter(s) {
            let term = m.as_str().trim_matches('・').trim_matches('ー');
            if term.chars().count() >= 3 && !config.glossary.contains_key(term) {
                *freq.entry(term.to_string()).or_insert(0) += 1;
            }
        }
    }
    let mut katakana_ranked: Vec<(String, usize)> = freq
        .into_iter()
        .filter(|(_, c)| *c >= 2)
        .collect();
    katakana_ranked.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));

    let mut candidates: Vec<String> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();

    for (term, _) in katakana_ranked.into_iter().take(70) {
        if seen.insert(term.clone()) {
            candidates.push(term);
        }
    }

    // 2. 从扫描结果前段（System/Actors/Classes/Skills/Items）采集高频短专有名词
    for s in texts.iter().take(400) {
        let t = s.trim();
        let clen = t.chars().count();
        if (2..=12).contains(&clen)
            && !t.contains('\n')
            && !t.contains('\\')
            && !config.glossary.contains_key(t)
            && !is_already_target_language(t, &config.source_lang, &config.target_lang)
            && seen.insert(t.to_string())
        {
            candidates.push(t.to_string());
            if candidates.len() >= 110 {
                break;
            }
        }
    }

    if candidates.is_empty() {
        return Ok(GlossaryExtractResult {
            glossary: HashMap::new(),
            notes: "未发现新的高频待统一专有名词（可能已全部收录在术语表中）。".to_string(),
            candidate_count: 0,
        });
    }

    let sample_dialogues: Vec<String> = texts
        .iter()
        .filter(|s| {
            let n = s.chars().count();
            (18..=90).contains(&n) && count_japanese_kana(s) >= 4
        })
        .take(10)
        .cloned()
        .collect();

    let sys_prompt = "You are a video game localization terminology analyst. \
Extract consistent proper nouns (character names, places, organizations, recurring skills/items/UI terms) from the candidate list and sample dialogue, and map each to a concise, unified target-language translation. \
Return ONLY one valid JSON object with exact schema: {\"glossary\": {\"<source_term>\": \"<target_term>\"}, \"notes\": \"<1-2 sentence style/worldview summary>\"}. \
Exclude generic common words or meaningless fragments; keep 20-80 high-value entries.";

    let user_prompt = format!(
        "Source language: {}, Target language: {}\nCandidate terms ({}):\n{}\n\nSample lines:\n{}",
        config.source_lang,
        config.target_lang,
        candidates.len(),
        serde_json::to_string(&candidates).unwrap_or_default(),
        sample_dialogues.join("\n")
    );

    let endpoint = format!("{}/chat/completions", profile.base_url.trim_end_matches('/'));
    let mut body = json!({
        "model": profile.model,
        "temperature": 0.2,
        "messages": [
            { "role": "system", "content": sys_prompt },
            { "role": "user", "content": user_prompt }
        ],
        "response_format": { "type": "json_object" }
    });

    let mut payload = Value::Null;
    for attempt in 0..2 {
        if cancel.load(Ordering::Relaxed) {
            return Err("CANCELLED".to_string());
        }
        let mut req = http.post(&endpoint).json(&body);
        if !profile.api_key.trim().is_empty() {
            req = req.bearer_auth(profile.api_key.trim());
        }
        let resp = tokio::select! {
            _ = cancel_notify.notified() => {
                return Err("CANCELLED".to_string());
            }
            r = req.send() => r.map_err(|e| format!("勘探 Agent 请求失败: {e}"))?
        };
        let status = resp.status();
        if status.as_u16() == 400 && attempt == 0 && body.get("response_format").is_some() {
            if let Some(obj) = body.as_object_mut() {
                obj.remove("response_format");
            }
            continue;
        }
        if !status.is_success() {
            let txt = resp.text().await.unwrap_or_default();
            return Err(format!("勘探 Agent 接口错误 {status}: {txt}"));
        }
        payload = tokio::select! {
            _ = cancel_notify.notified() => {
                return Err("CANCELLED".to_string());
            }
            j = resp.json() => j.map_err(|e| format!("勘探 Agent 响应解析失败: {e}"))?
        };
        break;
    }

    let content = payload["choices"][0]["message"]["content"]
        .as_str()
        .ok_or_else(|| "勘探 Agent 响应缺少 content".to_string())?;

    let think_re = Regex::new(r"(?s)<think>.*?(?:</think>|$)").expect("valid think regex");
    let no_think = think_re.replace_all(content, "");
    let cleaned = no_think
        .trim()
        .trim_start_matches("```json")
        .trim_start_matches("```")
        .trim_end_matches("```")
        .trim();
    let json_slice = match (cleaned.find('{'), cleaned.rfind('}')) {
        (Some(s), Some(e)) if e >= s => &cleaned[s..=e],
        _ => cleaned,
    };

    let parsed: Value = serde_json::from_str(json_slice)
        .map_err(|e| format!("勘探 Agent 返回非 JSON: {e}"))?;

    let mut extracted = HashMap::new();
    if let Some(obj) = parsed.get("glossary").and_then(|v| v.as_object()) {
        for (k, v) in obj {
            if let Some(dst) = v.as_str() {
                let kt = k.trim();
                let dt = dst.trim();
                if !kt.is_empty() && !dt.is_empty() && kt != dt {
                    extracted.insert(kt.to_string(), dt.to_string());
                }
            }
        }
    }
    let notes = parsed
        .get("notes")
        .and_then(|v| v.as_str())
        .unwrap_or_default()
        .trim()
        .to_string();

    Ok(GlossaryExtractResult {
        glossary: extracted,
        notes,
        candidate_count: candidates.len(),
    })
}

/// 纯 Rust 毫秒级规则质检：扫描已缓存译文，精准定位残留假名、术语不统一、控制符损坏和拒答残留（零 LLM 开销）
pub fn audit_cached_translations(
    dict: &HashMap<String, String>,
    glossary: &HashMap<String, String>,
    source_lang: &str,
    target_lang: &str,
) -> AuditSummary {
    let mut issues = Vec::new();
    let mut kana_count = 0usize;
    let mut glossary_count = 0usize;
    let mut placeholder_count = 0usize;
    let mut refusal_count = 0usize;

    let active_glossary: Vec<(&str, &str)> = glossary
        .iter()
        .filter(|(k, v)| k.chars().count() >= 2 && !v.trim().is_empty())
        .map(|(k, v)| (k.as_str(), v.as_str()))
        .collect();

    for (src, dst) in dict {
        if src.trim().is_empty() {
            continue;
        }
        // 1. 拒答残留检测
        if is_llm_refusal(src, dst) {
            refusal_count += 1;
            issues.push(AuditIssue {
                source: src.clone(),
                translated: dst.clone(),
                kind: "refusal".to_string(),
                detail: "检测到模型拒答/说教残留".to_string(),
            });
            continue;
        }

        // 2. 控制符完整性检测
        let prot_src = mask_placeholders(src);
        if !prot_src.tokens.is_empty() {
            let missing_toks: Vec<&str> = prot_src
                .tokens
                .iter()
                .filter(|t| !dst.contains(t.as_str()))
                .map(|s| s.as_str())
                .collect();
            if !missing_toks.is_empty() {
                placeholder_count += 1;
                issues.push(AuditIssue {
                    source: src.clone(),
                    translated: dst.clone(),
                    kind: "placeholder".to_string(),
                    detail: format!("缺失控制符: {}", missing_toks.join(", ")),
                });
                continue;
            }
        }

        // 3. 残留日文假名 / 漏翻检测
        if target_lang.starts_with("zh") && source_lang != "en" {
            let src_kana = count_japanese_kana(src);
            let dst_kana = count_japanese_kana(dst);
            if (src_kana >= 3 && dst_kana >= 3) || (src_kana >= 2 && src.trim() == dst.trim()) {
                kana_count += 1;
                issues.push(AuditIssue {
                    source: src.clone(),
                    translated: dst.clone(),
                    kind: "untranslated_kana".to_string(),
                    detail: format!("译文残留 {dst_kana} 个日文假名"),
                });
                continue;
            }
        }

        // 4. 术语表一致性检测
        if !active_glossary.is_empty() {
            for &(gk, gv) in &active_glossary {
                if src.contains(gk) && !dst.contains(gv) {
                    glossary_count += 1;
                    issues.push(AuditIssue {
                        source: src.clone(),
                        translated: dst.clone(),
                        kind: "glossary".to_string(),
                        detail: format!("术语不统一: 应将「{gk}」译为「{gv}」"),
                    });
                    break;
                }
            }
        }
    }

    let total_issues = issues.len();
    AuditSummary {
        total_checked: dict.len(),
        total_issues,
        kana_count,
        glossary_count,
        placeholder_count,
        refusal_count,
        issues,
    }
}

/// 审校 Agent（Phase 2）：仅对规则质检筛出的异常词条执行定向重译与修复，支持独立润色模型与即时手动停止
pub async fn run_qa_fix_agent(
    http: &Client,
    config: &TranslatorConfig,
    issues: &[AuditIssue],
    cancel: &AtomicBool,
    cancel_notify: &Notify,
) -> Result<(Vec<(String, String)>, bool), String> {
    if issues.is_empty() {
        return Ok((Vec::new(), false));
    }

    let eff_cfg = resolve_agent_config(config);
    let sources: Vec<String> = issues.iter().map(|i| i.source.clone()).collect();
    let mut fixed_pairs = Vec::new();
    let mut cancelled = false;

    for chunk in sources.chunks(16) {
        if cancel.load(Ordering::Relaxed) {
            cancelled = true;
            break;
        }
        let chunk_vec = chunk.to_vec();
        let out = tokio::select! {
            _ = cancel_notify.notified() => {
                cancelled = true;
                break;
            }
            res = translate_batch(http, &eff_cfg, &chunk_vec) => res?
        };
        for (i, trans) in out.into_iter().enumerate() {
            let src = &chunk_vec[i];
            if !trans.trim().is_empty() && !is_llm_refusal(src, &trans) {
                let prot = mask_placeholders(src);
                let safe_trans = if !prot.tokens.is_empty() {
                    unmask_placeholders(&trans, &prot.tokens)
                } else {
                    trans
                };
                fixed_pairs.push((src.clone(), safe_trans));
            }
        }
    }

    Ok((fixed_pairs, cancelled))
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PolishSummary {
    pub polished: usize,
    pub total: usize,
    pub cancelled: bool,
    pub model_used: String,
}

/// 独立二阶段润色 Agent：使用用户配置的「润色/审校专用模型」（未指定则跟随主模型），结合原文 + 初译 + 润色风格与术语表精修译文
pub async fn polish_batch_once(
    http: &Client,
    config: &TranslatorConfig,
    pairs: &[(String, String)],
    cancel: &AtomicBool,
    cancel_notify: &Notify,
) -> Result<Vec<(String, String)>, String> {
    if cancel.load(Ordering::Relaxed) {
        return Err("CANCELLED".to_string());
    }
    let profile = resolve_agent_profile(config)?;
    let style_hint = match config.polish_style.as_str() {
        "faithful" => "Faithful & concise: preserve exact original meaning, clear and idiomatic.",
        "fantasy" => "Epic fantasy RPG prose: atmospheric, literary, and cohesive.",
        "wuxia" => "Classical wuxia / xianxia style: refined, crisp, and evocative.",
        _ => "Light-novel / ACG localization: natural, lively, colloquial, matching character tone.",
    };

    let mut masked_tokens = Vec::with_capacity(pairs.len());
    let mut input_map = serde_json::Map::new();
    for (idx, (src, draft)) in pairs.iter().enumerate() {
        let p_src = mask_placeholders(src);
        let p_dst = mask_placeholders(draft);
        masked_tokens.push((src.clone(), p_src.tokens));
        input_map.insert(
            idx.to_string(),
            json!({ "src": p_src.masked, "draft": p_dst.masked }),
        );
    }

    let mut glossary_lines = Vec::new();
    for (k, v) in &config.glossary {
        if !k.trim().is_empty()
            && !v.trim().is_empty()
            && pairs.iter().any(|(s, _)| s.contains(k.as_str()))
        {
            glossary_lines.push(format!("{k} => {v}"));
        }
    }
    let glossary_block = if glossary_lines.is_empty() {
        String::new()
    } else {
        format!("\nGlossary (must follow strictly):\n{}", glossary_lines.join("\n"))
    };

    let sys_prompt = format!(
        "You are a senior video game localization editor performing a second-pass literary polish.\n\
Target language: {}.\n\
Style: {style_hint}\n\
Rules:\n\
1. Input is a JSON object mapping numeric string keys to {{\"src\": \"...\", \"draft\": \"...\"}}.\n\
2. Return ONLY one valid JSON object mapping the exact same keys (\"0\", \"1\", ...) to the polished target-language string.\n\
3. Preserve every placeholder token such as [[0]], [[1]] and line breaks verbatim.\n\
4. Improve naturalness, character voice, and fluency while staying 100% faithful to src without omitting or censoring content.{glossary_block}",
        config.target_lang
    );

    let endpoint = format!("{}/chat/completions", profile.base_url.trim_end_matches('/'));
    let mut body = json!({
        "model": profile.model,
        "temperature": profile.temperature.clamp(0.1, 0.7),
        "messages": [
            { "role": "system", "content": sys_prompt },
            { "role": "user", "content": Value::Object(input_map).to_string() }
        ],
        "response_format": { "type": "json_object" }
    });

    let mut payload = Value::Null;
    for attempt in 0..2 {
        if cancel.load(Ordering::Relaxed) {
            return Err("CANCELLED".to_string());
        }
        let mut req = http.post(&endpoint).json(&body);
        if !profile.api_key.trim().is_empty() {
            req = req.bearer_auth(profile.api_key.trim());
        }
        let resp = tokio::select! {
            _ = cancel_notify.notified() => return Err("CANCELLED".to_string()),
            r = req.send() => r.map_err(|e| format!("润色 Agent 请求失败: {e}"))?
        };
        let status = resp.status();
        if status.as_u16() == 400 && attempt == 0 && body.get("response_format").is_some() {
            if let Some(obj) = body.as_object_mut() {
                obj.remove("response_format");
            }
            continue;
        }
        if !status.is_success() {
            let txt = resp.text().await.unwrap_or_default();
            return Err(format!("润色 Agent 接口错误 {status}: {txt}"));
        }
        payload = tokio::select! {
            _ = cancel_notify.notified() => return Err("CANCELLED".to_string()),
            j = resp.json() => j.map_err(|e| format!("润色 Agent 响应解析失败: {e}"))?
        };
        break;
    }

    let content = payload["choices"][0]["message"]["content"]
        .as_str()
        .ok_or_else(|| "润色 Agent 响应缺少 content".to_string())?;
    let parsed_map = parse_tolerant_translation_map(content, pairs.len())
        .map_err(|e| format!("润色 Agent 返回无法解析为 JSON 映射: {e}"))?;

    let mut out = Vec::new();
    for (idx, (src, tokens)) in masked_tokens.into_iter().enumerate() {
        if let Some(polished) = parsed_map.get(&idx.to_string()).and_then(|v| v.as_str()) {
            let restored = if !tokens.is_empty() {
                unmask_placeholders(polished, &tokens)
            } else {
                polished.to_string()
            };
            if !restored.trim().is_empty() && !is_llm_refusal(&src, &restored) {
                let all_toks_ok = tokens.iter().all(|t| restored.contains(t.as_str()));
                if all_toks_ok {
                    out.push((src, restored));
                }
            }
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_audit_detects_kana_glossary_placeholder_refusal() {
        let mut dict = HashMap::new();
        dict.insert("\\h[5]ユミルの心臓だ！".to_string(), "这是伊米尔之心！".to_string());
        dict.insert("ユミルの心臓を探す".to_string(), "寻找伊米尔之心".to_string());
        dict.insert("こんにちは世界".to_string(), "こんにちは世界".to_string());
        dict.insert("戦う".to_string(), "抱歉，我无法翻译此类内容".to_string());
        dict.insert("アイテム".to_string(), "道具".to_string());

        let mut glossary = HashMap::new();
        glossary.insert("ユミルの心臓".to_string(), "尤弥尔之心".to_string());

        let res = audit_cached_translations(&dict, &glossary, "ja", "zh-CN");
        assert_eq!(res.total_checked, 5);
        assert_eq!(res.placeholder_count, 1);
        assert_eq!(res.glossary_count, 1);
        assert_eq!(res.kana_count, 1);
        assert_eq!(res.refusal_count, 1);
        assert_eq!(res.total_issues, 4);
    }
}
