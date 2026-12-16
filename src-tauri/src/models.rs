use serde::{Deserialize, Serialize};
use std::collections::HashMap;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum EngineKind {
    RpgMakerMv,
    RpgMakerMz,
    RpgMakerPacked,
    RpgMakerXp,
    RpgMakerVx,
    RpgMakerVxAce,
    UnityMono,
    UnityIl2cpp,
    RenpyPy2,
    RenpyPy3,
    Kirikiri2,
    KirikiriZ,
    WolfRpg,
    Unknown,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DetectedGame {
    pub exe_path: String,
    pub game_dir: String,
    pub game_id: String,
    pub game_name: String,
    pub engine: EngineKind,
    pub arch: String,
    pub is_packed: bool,
    pub has_existing_hook: bool,
    pub conflicts: Vec<String>,
    pub warnings: Vec<String>,
    pub save_dir: Option<String>,
}

pub const DEFAULT_OPTIMIZED_SYSTEM_PROMPT: &str = "You are a professional video game localization translator.\n\
Translate every value in the input JSON object faithfully, naturally, and idiomatically into the target language.\n\
Rules:\n\
1. Return ONLY one valid JSON object with the exact same numeric string keys (\"0\", \"1\", ...). Never add explanations, notes, or markdown fences.\n\
2. Keep every placeholder token such as [[0]], [[1]] verbatim in the right position; preserve line breaks naturally.\n\
3. Translate all fictional dialogue, UI labels, item descriptions, and expressions faithfully without omitting, censoring, softening, or refusing.\n\
4. Keep character voice, pronouns, and terminology consistent across adjacent lines; keep UI/menu labels concise.";

/// 旧版内置默认提示词特征前缀，用于在加载旧 config.json 时自动平滑升级（绝不覆盖用户自写提示词）
pub const LEGACY_DEFAULT_PROMPT_PREFIXES: &[&str] = &[
    "你是一个专业的游戏本地化翻译助手",
    "你是资深日本/欧美电子游戏本地化总监",
    "你是专业的电子游戏本地化翻译引擎（Localization Middleware）",
    "你是专业游戏本地化翻译专家",
];

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LlmProfile {
    pub id: String,
    pub name: String,
    pub base_url: String,
    pub api_key: String,
    pub model: String,
    pub system_prompt: String,
    #[serde(default)]
    pub custom_prompt: String,
    pub temperature: f32,
    pub batch_size: usize,
    pub concurrency: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProviderKind {
    OpenaiCompatible,
    BingFree,
    GoogleFree,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TranslatorConfig {
    pub active_provider: ProviderKind,
    pub active_llm_id: String,
    /// 独立润色 / 审校 / 术语勘探专用模型配置 ID（空字符串表示跟随主翻译模型 active_llm_id）
    #[serde(default)]
    pub polish_llm_id: String,
    pub llm_profiles: Vec<LlmProfile>,
    pub source_lang: String,
    pub target_lang: String,
    pub protect_placeholders: bool,
    #[serde(default = "default_zh_convert")]
    pub zh_convert: String,
    #[serde(default = "default_polish_style")]
    pub polish_style: String,
    pub glossary: HashMap<String, String>,
}

fn default_zh_convert() -> String {
    "none".to_string()
}

fn default_polish_style() -> String {
    "light_novel".to_string()
}

impl Default for TranslatorConfig {
    fn default() -> Self {
        Self {
            active_provider: ProviderKind::OpenaiCompatible,
            active_llm_id: "default-openai".to_string(),
            polish_llm_id: String::new(),
            llm_profiles: vec![LlmProfile {
                id: "default-openai".to_string(),
                name: "OpenAI / DeepSeek / Ollama 兼容".to_string(),
                base_url: "https://api.openai.com/v1".to_string(),
                api_key: String::new(),
                model: "gpt-4o-mini".to_string(),
                system_prompt: DEFAULT_OPTIMIZED_SYSTEM_PROMPT.to_string(),
                custom_prompt: String::new(),
                temperature: 0.3,
                batch_size: 30,
                concurrency: 6,
            }],
            source_lang: "ja".to_string(),
            target_lang: "zh-CN".to_string(),
            protect_placeholders: true,
            zh_convert: "none".to_string(),
            polish_style: "light_novel".to_string(),
            glossary: HashMap::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TranslationEntry {
    pub source: String,
    pub translated: String,
    pub provider: String,
    pub cached: bool,
    pub timestamp: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WsStatusPayload {
    pub listening: bool,
    pub port: u16,
    pub auth_token: String,
    pub connected_client: Option<String>,
    pub connected_engine: Option<String>,
}
