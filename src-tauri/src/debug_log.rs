use chrono::Local;
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use tauri::{AppHandle, Emitter};

const MAX_MEMORY_LOGS: usize = 600;
const MAX_LOG_FILE_BYTES: u64 = 2 * 1024 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DebugLogEntry {
    pub id: u64,
    pub timestamp: String,
    pub level: String,
    pub category: String,
    pub message: String,
}

pub struct DebugLogger {
    enabled: AtomicBool,
    flag_file: PathBuf,
    entries: Mutex<VecDeque<DebugLogEntry>>,
    seq: Mutex<u64>,
    log_file: PathBuf,
}

impl DebugLogger {
    pub fn new(app_data_dir: &Path) -> Self {
        let _ = fs::create_dir_all(app_data_dir);
        let log_file = app_data_dir.join("tc_debug.log");
        let flag_file = app_data_dir.join("debug_enabled");
        let enabled = flag_file.exists();
        // 仅在启用诊断模式时检查/截断旧日志，默认关闭零磁盘 I/O
        if enabled {
            if let Ok(meta) = fs::metadata(&log_file) {
                if meta.len() > MAX_LOG_FILE_BYTES {
                    let _ = fs::write(&log_file, "");
                }
            }
        }
        Self {
            enabled: AtomicBool::new(enabled),
            flag_file,
            entries: Mutex::new(VecDeque::with_capacity(MAX_MEMORY_LOGS)),
            seq: Mutex::new(1),
            log_file,
        }
    }

    pub fn is_enabled(&self) -> bool {
        self.enabled.load(Ordering::Relaxed)
    }

    pub fn set_enabled(&self, enabled: bool) {
        self.enabled.store(enabled, Ordering::Relaxed);
        if enabled {
            let _ = fs::write(&self.flag_file, "1");
        } else {
            let _ = fs::remove_file(&self.flag_file);
        }
    }

    pub fn log(&self, app: Option<&AppHandle>, level: &str, category: &str, message: impl Into<String>) {
        if !self.is_enabled() {
            return;
        }
        let msg = message.into();
        let ts = Local::now().format("%H:%M:%S%.3f").to_string();
        let id = {
            let mut s = self.seq.lock().unwrap_or_else(|e| e.into_inner());
            let cur = *s;
            *s += 1;
            cur
        };

        let entry = DebugLogEntry {
            id,
            timestamp: ts.clone(),
            level: level.to_uppercase(),
            category: category.to_uppercase(),
            message: msg.clone(),
        };

        if let Ok(mut guard) = self.entries.lock() {
            if guard.len() >= MAX_MEMORY_LOGS {
                guard.pop_front();
            }
            guard.push_back(entry.clone());
        }

        if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(&self.log_file) {
            let _ = writeln!(f, "[{ts}] [{}/{}] {msg}", entry.level, entry.category);
        }

        if let Some(a) = app {
            let _ = a.emit("debug:log", &entry);
        }
    }

    pub fn info(&self, app: Option<&AppHandle>, category: &str, message: impl Into<String>) {
        self.log(app, "INFO", category, message);
    }

    pub fn warn(&self, app: Option<&AppHandle>, category: &str, message: impl Into<String>) {
        self.log(app, "WARN", category, message);
    }

    pub fn error(&self, app: Option<&AppHandle>, category: &str, message: impl Into<String>) {
        self.log(app, "ERROR", category, message);
    }

    pub fn snapshot(&self) -> Vec<DebugLogEntry> {
        self.entries
            .lock()
            .map(|g| g.iter().cloned().collect())
            .unwrap_or_default()
    }

    pub fn clear(&self) {
        if let Ok(mut g) = self.entries.lock() {
            g.clear();
        }
        let _ = fs::write(&self.log_file, "");
    }

    pub fn log_file_path(&self) -> PathBuf {
        self.log_file.clone()
    }
}

fn read_tail_lines(path: &Path, max_lines: usize) -> Option<String> {
    let raw = fs::read_to_string(path).ok()?;
    let lines: Vec<&str> = raw.lines().collect();
    let start = lines.len().saturating_sub(max_lines);
    Some(lines[start..].join("\n"))
}

/// 采集当前完整脱敏诊断报告（环境信息 + 后端日志 + 游戏目录挂载状态 + BepInEx/NativeHook 日志尾部）
pub fn build_diagnostic_report(
    logger: &DebugLogger,
    app_data_dir: &Path,
    ws_port: u16,
    http_port: u16,
    connected_client: Option<&str>,
    connected_engine: Option<&str>,
    active_game_id: &str,
    provider_summary: &str,
    game_dir: Option<&str>,
    engine_label: Option<&str>,
    tracked_pid: Option<u32>,
) -> String {
    let mut out = String::new();
    out.push_str("=== Trans Console (TC-Next) Diagnostic Report ===\n");
    out.push_str(&format!("Generated: {}\n", Local::now().format("%Y-%m-%d %H:%M:%S")));
    out.push_str(&format!("DebugMode: {}\n", if logger.is_enabled() { "ON" } else { "OFF" }));
    out.push_str(&format!("OS: {} / Arch: {}\n", std::env::consts::OS, std::env::consts::ARCH));
    out.push_str(&format!("AppDataDir: {}\n", app_data_dir.display()));
    out.push_str(&format!("WS Port: {ws_port} | XUAT HTTP Port: {http_port}\n"));
    out.push_str(&format!(
        "Connected Client: {} | Connected Engine: {} | Active GameID: {}\n",
        connected_client.unwrap_or("<none>"),
        connected_engine.unwrap_or("<none>"),
        active_game_id
    ));
    out.push_str(&format!("Tracked PID: {:?} | Translator: {}\n", tracked_pid, provider_summary));

    if let Some(pid) = tracked_pid {
        out.push_str("\n--- Live Target Process Inspection (Win32 Toolhelp) ---\n");
        out.push_str(&crate::injector::inspect_process_diagnostics(pid));
    }

    #[cfg(target_os = "windows")]
    {
        if let Ok(output) = std::process::Command::new("wevtutil")
            .args([
                "qe",
                "Application",
                "/q:*[System[(EventID=1000)]]",
                "/c:3",
                "/rd:true",
                "/f:text",
            ])
            .output()
        {
            let text = String::from_utf8_lossy(&output.stdout);
            let trimmed = text.trim();
            if !trimmed.is_empty() {
                out.push_str("\n--- Recent Windows Application Crash Events (EventID=1000) ---\n");
                let lines: Vec<&str> = trimmed.lines().take(60).collect();
                out.push_str(&lines.join("\n"));
                out.push('\n');
            }
        }
    }

    if let Some(gd) = game_dir {
        let root = Path::new(gd);
        out.push_str("\n--- Target Game Inspection ---\n");
        out.push_str(&format!("GameDir: {gd}\n"));
        out.push_str(&format!("Detected Engine: {}\n", engine_label.unwrap_or("<unknown>")));

        let checks = [
            (".tcnext/tc-next.exe", root.join(".tcnext").join("tc-next.exe")),
            (".tcnext/ws_port", root.join(".tcnext").join("ws_port")),
            (".tcnext/auth_token", root.join(".tcnext").join("auth_token")),
            (".tcnext/TCNativeHook32.dll", root.join(".tcnext").join("TCNativeHook32.dll")),
            (".tcnext/TCNativeHook64.dll", root.join(".tcnext").join("TCNativeHook64.dll")),
            (".tcnext/native_hook.log", root.join(".tcnext").join("native_hook.log")),
            ("js/plugins/TCNextBridge.js", root.join("js").join("plugins").join("TCNextBridge.js")),
            ("www/js/plugins/TCNextBridge.js", root.join("www").join("js").join("plugins").join("TCNextBridge.js")),
            ("BepInEx/winhttp.dll", root.join("winhttp.dll")),
            ("BepInEx/plugins/TCNextUnityPlugin.dll", root.join("BepInEx").join("plugins").join("TCNextUnityPlugin.dll")),
            ("BepInEx/plugins/TCNextUnityIl2CppPlugin.dll", root.join("BepInEx").join("plugins").join("TCNextUnityIl2CppPlugin.dll")),
            ("BepInEx/plugins/XUnity.AutoTranslator", root.join("BepInEx").join("plugins").join("XUnity.AutoTranslator")),
            ("BepInEx/config/AutoTranslatorConfig.ini", root.join("BepInEx").join("config").join("AutoTranslatorConfig.ini")),
            ("game/tc_next_hook.rpy", root.join("game").join("tc_next_hook.rpy")),
        ];
        for (label, p) in checks {
            if p.exists() {
                out.push_str(&format!("  [OK] {label}\n"));
            }
        }

        // 检查 plugins.js 是否含 TCNextBridge
        for pj in [root.join("js").join("plugins.js"), root.join("www").join("js").join("plugins.js")] {
            if let Ok(content) = fs::read_to_string(&pj) {
                let has_bridge = content.contains("TCNextBridge");
                out.push_str(&format!(
                    "  [PLUGINS.JS] {} -> len={}, contains TCNextBridge={}\n",
                    pj.display(),
                    content.len(),
                    has_bridge
                ));
            }
        }

        // 抓取 .tcnext/native_hook.log 尾部
        if let Some(tail) = read_tail_lines(&root.join(".tcnext").join("native_hook.log"), 40) {
            out.push_str("\n--- .tcnext/native_hook.log (tail) ---\n");
            out.push_str(&tail);
            out.push('\n');
        }

        // 抓取 BepInEx/LogOutput.log 尾部
        if let Some(tail) = read_tail_lines(&root.join("BepInEx").join("LogOutput.log"), 50) {
            out.push_str("\n--- BepInEx/LogOutput.log (tail) ---\n");
            out.push_str(&tail);
            out.push('\n');
        }

        // 抓取 AutoTranslatorConfig.ini
        if let Some(ini) = read_tail_lines(&root.join("BepInEx").join("config").join("AutoTranslatorConfig.ini"), 40) {
            out.push_str("\n--- BepInEx/config/AutoTranslatorConfig.ini ---\n");
            out.push_str(&ini);
            out.push('\n');
        }
    }

    out.push_str("\n--- TC-Next Runtime Logs (recent) ---\n");
    let logs = logger.snapshot();
    let start = logs.len().saturating_sub(250);
    for entry in &logs[start..] {
        out.push_str(&format!(
            "[{}] [{}/{}] {}\n",
            entry.timestamp, entry.level, entry.category, entry.message
        ));
    }
    out
}
