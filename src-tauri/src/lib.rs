mod agent;
mod bepinex_installer;
mod cache;
mod cdp_injector;
mod debug_log;
mod engine_detector;
mod injector;
mod mem_scanner;
mod models;
mod rgss_scanner;
mod rpgmaker_static;
mod translator;
mod wolf_scanner;
mod ws_server;

use bepinex_installer::{
    ensure_bepinex_installed, ensure_unity_explorer_installed, ensure_xuat_installed,
};
use cache::TranslationCache;
use cdp_injector::launch_and_inject_cdp;
use engine_detector::{
    compute_game_id, deploy_custom_font_file, deploy_game_subbody, detect_game_from_exe,
    mount_nwjs_packed_zip, mount_renpy_hook, mount_rpgmaker_plugin, mount_unity_bridge,
    restore_nwjs_packed_zip, restore_renpy_hook, restore_rpgmaker_plugin, restore_unity_bridge,
};
use injector::{inject_dll_into_pid, list_running_processes, ProcessInfo};
use mem_scanner::{launch_external_ce, mem_first_scan, mem_next_scan, mem_write_value, MemScanResult, MemValueType};
use models::{DetectedGame, EngineKind, TranslatorConfig, WsStatusPayload};
use reqwest::Client;
use rpgmaker_static::{backup_save_directory, extract_game_static_texts};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use tauri::{Emitter, Manager, State};
use tokio::sync::RwLock;
use uuid::Uuid;
use ws_server::{start_ws_server, start_xuat_http_server, AppSharedState};

const RPGMAKER_BRIDGE_JS: &str = include_str!("../../plugins/rpgmaker-mv-mz/TCNextBridge.js");
const RENPY_HOOK_RPY: &str = include_str!("../../plugins/renpy/tc_next_hook.rpy");
const UNITY_MONO_DLL: &[u8] = include_bytes!("../../plugins/unity/bin/Release/net472/TCNextUnityPlugin.dll");
const UNITY_IL2CPP_DLL: &[u8] = include_bytes!("../../plugins/unity-il2cpp/bin/Release/net6.0/TCNextUnityIl2CppPlugin.dll");
const NATIVE_HOOK_32_DLL: &[u8] = include_bytes!("../../plugins/native-hooks/TCNativeHook32.dll");
const NATIVE_HOOK_64_DLL: &[u8] = include_bytes!("../../plugins/native-hooks/TCNativeHook64.dll");

#[tauri::command]
async fn get_ws_status(state: State<'_, Arc<AppSharedState>>) -> Result<WsStatusPayload, String> {
    Ok(state.status())
}

#[tauri::command]
async fn get_live_translate_mode(state: State<'_, Arc<AppSharedState>>) -> Result<String, String> {
    Ok(state.live_mode_str().to_string())
}

#[tauri::command]
async fn set_live_translate_mode(
    app: tauri::AppHandle,
    state: State<'_, Arc<AppSharedState>>,
    mode: String,
) -> Result<String, String> {
    let applied = state.set_live_mode_str(mode.trim());
    if applied == "stopped" {
        state.pretranslate_cancel.store(true, Ordering::Relaxed);
    } else if applied == "running" {
        if let Some(tx) = state.client_tx.read().await.as_ref() {
            let _ = tx.send(json!({ "id": "resume", "method": "text.resume", "params": {} }).to_string());
        }
    }
    state.logger.info(
        Some(&app),
        "TRANSLATE",
        format!("实时翻译状态切换为: {applied}"),
    );
    let _ = app.emit("translation:liveMode", applied);
    Ok(applied.to_string())
}

#[tauri::command]
async fn get_config(state: State<'_, Arc<AppSharedState>>) -> Result<TranslatorConfig, String> {
    Ok(state.config.read().await.clone())
}

#[tauri::command]
async fn update_config(state: State<'_, Arc<AppSharedState>>, config: TranslatorConfig) -> Result<(), String> {
    if let Some(parent) = state.config_path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Ok(json_str) = serde_json::to_string_pretty(&config) {
        std::fs::write(&state.config_path, json_str)
            .map_err(|e| format!("保存配置到磁盘失败: {e}"))?;
    }
    *state.config.write().await = config;
    Ok(())
}

#[tauri::command]
async fn test_translation(state: State<'_, Arc<AppSharedState>>, sample: String) -> Result<String, String> {
    let cfg = state.config.read().await.clone();
    let res = translator::translate_batch(&state.http, &cfg, &[sample]).await?;
    Ok(res.into_iter().next().unwrap_or_default())
}

#[tauri::command]
async fn detect_game(
    app: tauri::AppHandle,
    state: State<'_, Arc<AppSharedState>>,
    exe_path: String,
) -> Result<DetectedGame, String> {
    match detect_game_from_exe(&exe_path) {
        Ok(g) => {
            state.logger.info(
                Some(&app),
                "DETECT",
                format!(
                    "识别游戏成功: name={}, engine={:?}, arch={}, dir={}, packed={}",
                    g.game_name, g.engine, g.arch, g.game_dir, g.is_packed
                ),
            );
            Ok(g)
        }
        Err(e) => {
            state.logger.error(Some(&app), "DETECT", format!("识别游戏失败 ({exe_path}): {e}"));
            Err(e)
        }
    }
}

#[tauri::command]
async fn mount_game_bridge(
    app: tauri::AppHandle,
    state: State<'_, Arc<AppSharedState>>,
    game_dir: String,
    exe_path: Option<String>,
    arch: Option<String>,
    engine: EngineKind,
    include_unity_explorer: Option<bool>,
) -> Result<String, String> {
    let port = state.ws_port.load(Ordering::Relaxed);
    let http_port = state.http_port.load(Ordering::Relaxed);
    let game_id = compute_game_id(std::path::Path::new(&game_dir));
    state.logger.info(
        Some(&app),
        "MOUNT",
        format!(
            "开始挂载: engine={:?}, arch={:?}, wsPort={}, httpPort={}, gameId={}, dir={}",
            engine, arch, port, http_port, game_id, game_dir
        ),
    );
    let cfg_snapshot = state.config.read().await.clone();
    let mut bepinex_installed_now = false;
    let mounted_path = match engine {
        EngineKind::RpgMakerMv | EngineKind::RpgMakerMz => {
            mount_rpgmaker_plugin(&game_dir, &engine, port, &state.auth_token, RPGMAKER_BRIDGE_JS)?
        }
        EngineKind::RpgMakerPacked => {
            if let Some(patched_path) = mount_nwjs_packed_zip(
                &game_dir,
                exe_path.as_deref(),
                port,
                &state.auth_token,
                RPGMAKER_BRIDGE_JS,
            )? {
                patched_path
            } else {
                let exe = exe_path.ok_or_else(|| "单文件封包游戏需要提供 .exe 路径".to_string())?;
                return launch_and_inject_cdp(
                    &state.http,
                    &exe,
                    port,
                    &state.auth_token,
                    RPGMAKER_BRIDGE_JS,
                )
                .await;
            }
        }
        EngineKind::RenpyPy2 | EngineKind::RenpyPy3 => {
            mount_renpy_hook(&game_dir, port, &state.auth_token, RENPY_HOOK_RPY)?
        }
        EngineKind::UnityMono | EngineKind::UnityIl2cpp => {
            bepinex_installed_now = ensure_bepinex_installed(
                &state.http,
                &state.app_data_dir,
                &game_dir,
                &engine,
                arch.as_deref().unwrap_or("x64"),
            )
            .await?;
            ensure_xuat_installed(
                &state.http,
                &state.app_data_dir,
                &game_dir,
                &engine,
                http_port,
                &cfg_snapshot.source_lang,
                &cfg_snapshot.target_lang,
                &game_id,
            )
            .await?;
            if include_unity_explorer.unwrap_or(false) {
                ensure_unity_explorer_installed(
                    &state.http,
                    &state.app_data_dir,
                    &game_dir,
                    &engine,
                )
                .await?;
            }
            // 已由 XUnity.AutoTranslator 接管 Unity 全文本框架，移除旧版轻量 WS 插件避免在 Unity 5.x CLR 2.0 崩溃或双重 Hook 冲突
            let plugins_dir = std::path::PathBuf::from(&game_dir).join("BepInEx").join("plugins");
            for old_dll in ["TCNextUnityPlugin.dll", "TCNextUnityIl2CppPlugin.dll"] {
                let p = plugins_dir.join(old_dll);
                if p.exists() {
                    let _ = std::fs::remove_file(&p);
                }
            }
            std::path::PathBuf::from(&game_dir)
                .join("BepInEx")
                .join("config")
                .join("AutoTranslatorConfig.ini")
                .to_string_lossy()
                .to_string()
        }
        EngineKind::RpgMakerXp
        | EngineKind::RpgMakerVx
        | EngineKind::RpgMakerVxAce
        | EngineKind::Kirikiri2
        | EngineKind::KirikiriZ
        | EngineKind::WolfRpg => {
            let sub_dir = std::path::PathBuf::from(&game_dir).join(".tcnext");
            std::fs::create_dir_all(&sub_dir).map_err(|e| format!("创建 .tcnext 目录失败: {e}"))?;
            let is_x64 = arch.as_deref() == Some("x64") || matches!(engine, EngineKind::KirikiriZ);
            let (dll_name, dll_bytes) = if is_x64 {
                ("TCNativeHook64.dll", NATIVE_HOOK_64_DLL)
            } else {
                ("TCNativeHook32.dll", NATIVE_HOOK_32_DLL)
            };
            let dll_path = sub_dir.join(dll_name);
            std::fs::write(&dll_path, dll_bytes).map_err(|e| format!("写入 {dll_name} 失败: {e}"))?;
            dll_path.to_string_lossy().to_string()
        }
        _ => return Err("未能识别该引擎，请在高级选项中手动指定引擎类型后重试。".to_string()),
    };

    // 同步部署独立子体 (.tcnext/tc-next.exe + 配置 + 该游戏已有缓存) 到游戏目录
    let game_id = compute_game_id(std::path::Path::new(&game_dir));
    let cfg = state.config.read().await.clone();
    let existing_dict = state
        .cache
        .export_json(&game_id, &cfg.target_lang)
        .unwrap_or_default();
    if let Ok(sub_dir) = deploy_game_subbody(
        &game_dir,
        exe_path.as_deref(),
        &game_id,
        &state.auth_token,
        &cfg,
        &existing_dict,
    ) {
        let sub_path = std::path::Path::new(&sub_dir);
        let _ = std::fs::write(sub_path.join("ws_port"), port.to_string());
        if !existing_dict.is_empty() {
            if let Ok(dict_json) = serde_json::to_string(&existing_dict) {
                let _ = std::fs::write(sub_path.join("tc_next_dict.json"), dict_json);
            }
        }
        if bepinex_installed_now {
            let _ = std::fs::write(sub_path.join("bepinex_installed_by_tc"), "1");
        }
        // 同步诊断模式开关到游戏目录 .tcnext/debug_enabled（关闭时清理）
        let dbg_flag = sub_path.join("debug_enabled");
        if state.logger.is_enabled() {
            let _ = std::fs::write(&dbg_flag, "1");
        } else {
            let _ = std::fs::remove_file(&dbg_flag);
        }
    }

    state.logger.info(
        Some(&app),
        "MOUNT",
        format!("挂载完成: mounted_path={mounted_path}"),
    );
    Ok(mounted_path)
}

#[tauri::command]
async fn restore_game_bridge(
    app: tauri::AppHandle,
    state: State<'_, Arc<AppSharedState>>,
    game_dir: String,
    engine: EngineKind,
) -> Result<(), String> {
    // 卸载保护：先将游戏目录 .tcnext/cache.sqlite 中独立运行期间新增的译文回流合并到主程序数据库，防止丢失！
    let game_id = compute_game_id(std::path::Path::new(&game_dir));
    let target_lang = state.config.read().await.target_lang.clone();
    let sub_db = std::path::Path::new(&game_dir).join(".tcnext").join("cache.sqlite");
    if sub_db.exists() {
        if let Ok(sub_cache) = TranslationCache::open(&sub_db) {
            if let Ok(sub_dict) = sub_cache.export_json(&game_id, &target_lang) {
                if !sub_dict.is_empty() {
                    if let Ok(merged) = state.cache.import_json(&game_id, &target_lang, sub_dict) {
                        state.logger.info(
                            Some(&app),
                            "RESTORE",
                            format!("卸载前已自动回流合并 {merged} 条子体缓存到主数据库"),
                        );
                    }
                }
            }
        }
    }

    state.logger.info(
        Some(&app),
        "RESTORE",
        format!("开始卸载还原: engine={:?}, dir={game_dir}", engine),
    );
    let res = match engine {
        EngineKind::RpgMakerMv | EngineKind::RpgMakerMz => {
            restore_rpgmaker_plugin(&game_dir, &engine)
        }
        EngineKind::RpgMakerPacked => restore_nwjs_packed_zip(&game_dir),
        EngineKind::RenpyPy2 | EngineKind::RenpyPy3 => restore_renpy_hook(&game_dir),
        EngineKind::UnityMono | EngineKind::UnityIl2cpp => restore_unity_bridge(&game_dir),
        EngineKind::RpgMakerXp
        | EngineKind::RpgMakerVx
        | EngineKind::RpgMakerVxAce
        | EngineKind::Kirikiri2
        | EngineKind::KirikiriZ
        | EngineKind::WolfRpg => engine_detector::remove_game_subbody(&game_dir),
        _ => Err("该引擎无需磁盘卸载".to_string()),
    };
    if let Err(ref e) = res {
        state.logger.error(Some(&app), "RESTORE", format!("卸载还原失败: {e}"));
    } else {
        state.logger.info(Some(&app), "RESTORE", "卸载还原成功");
    }
    res
}

#[tauri::command]
async fn list_processes() -> Result<Vec<ProcessInfo>, String> {
    list_running_processes()
}

#[tauri::command]
async fn inject_dll(
    app: tauri::AppHandle,
    state: State<'_, Arc<AppSharedState>>,
    pid: u32,
    dll_path: String,
) -> Result<String, String> {
    state.logger.info(
        Some(&app),
        "INJECT",
        format!("尝试向 PID={pid} 注入 DLL: {dll_path}"),
    );
    match inject_dll_into_pid(pid, &dll_path) {
        Ok(detail) => {
            let proc_info = injector::inspect_process_diagnostics(pid);
            state.logger.info(
                Some(&app),
                "INJECT",
                format!("注入并核验通过 PID={pid}: {detail} | {}", proc_info.replace('\n', " ; ")),
            );
            Ok(detail)
        }
        Err(e) => {
            state.logger.error(Some(&app), "INJECT", format!("向 PID={pid} 注入失败: {e}"));
            Err(e)
        }
    }
}

#[tauri::command]
async fn mem_scan_first(
    state: State<'_, Arc<AppSharedState>>,
    pid: u32,
    value_type: MemValueType,
    value: String,
) -> Result<MemScanResult, String> {
    let (session, res) = mem_first_scan(pid, value_type, &value)?;
    *state.mem_session.lock().map_err(|e| e.to_string())? = Some(session);
    Ok(res)
}

#[tauri::command]
async fn mem_scan_next(
    state: State<'_, Arc<AppSharedState>>,
    mode: String,
    value: String,
) -> Result<MemScanResult, String> {
    let mut guard = state.mem_session.lock().map_err(|e| e.to_string())?;
    let session = guard
        .as_mut()
        .ok_or_else(|| "请先执行首次内存扫描".to_string())?;
    mem_next_scan(session, &mode, &value)
}

#[tauri::command]
async fn mem_write(
    state: State<'_, Arc<AppSharedState>>,
    address: String,
    value: String,
) -> Result<(), String> {
    let guard = state.mem_session.lock().map_err(|e| e.to_string())?;
    let session = guard
        .as_ref()
        .ok_or_else(|| "请先执行内存扫描以锁定目标进程".to_string())?;
    mem_write_value(session.pid, &session.value_type, &address, &value)
}

#[tauri::command]
async fn launch_ce(ce_path: String) -> Result<(), String> {
    launch_external_ce(&ce_path)
}

#[tauri::command]
async fn open_folder(path: String) -> Result<(), String> {
    let p = std::path::Path::new(&path);
    if !p.exists() {
        std::fs::create_dir_all(p).map_err(|e| format!("目录不存在且创建失败: {e}"))?;
    }
    #[cfg(target_os = "windows")]
    {
        std::process::Command::new("explorer")
            .arg(&path)
            .spawn()
            .map_err(|e| format!("打开文件夹失败: {e}"))?;
    }
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open")
            .arg(&path)
            .spawn()
            .map_err(|e| format!("打开文件夹失败: {e}"))?;
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        std::process::Command::new("xdg-open")
            .arg(&path)
            .spawn()
            .map_err(|e| format!("打开文件夹失败: {e}"))?;
    }
    Ok(())
}

#[tauri::command]
async fn get_app_data_path(state: State<'_, Arc<AppSharedState>>) -> Result<String, String> {
    Ok(state.app_data_dir.to_string_lossy().to_string())
}

/// 当用户直接双击游戏目录 .tcnext/tc-next.exe 独立打开子体时，自动返回宿主游戏可执行文件路径
#[tauri::command]
async fn get_subbody_host_exe(
    state: State<'_, Arc<AppSharedState>>,
) -> Result<Option<String>, String> {
    let dir = &state.app_data_dir;
    if !dir.join("portable").exists() {
        return Ok(None);
    }
    if let Ok(recorded) = std::fs::read_to_string(dir.join("host_exe")) {
        let trimmed = recorded.trim();
        if !trimmed.is_empty() && std::path::Path::new(trimmed).exists() {
            return Ok(Some(trimmed.to_string()));
        }
    }
    // 若用户移动了整个游戏文件夹，自动探测上一级目录中的宿主游戏主程序
    if let Some(parent) = dir.parent() {
        if let Ok(rd) = std::fs::read_dir(parent) {
            for ent in rd.flatten() {
                let p = ent.path();
                if p.extension()
                    .and_then(|e| e.to_str())
                    .map(|e| e.eq_ignore_ascii_case("exe"))
                    .unwrap_or(false)
                {
                    let name = p
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or_default()
                        .to_ascii_lowercase();
                    if !name.starts_with("unins")
                        && !name.contains("crashhandler")
                        && !name.starts_with("tc-next")
                        && !name.starts_with("tc-inject")
                    {
                        return Ok(Some(p.to_string_lossy().to_string()));
                    }
                }
            }
        }
    }
    Ok(None)
}

#[tauri::command]
async fn deploy_game_font(
    game_dir: String,
    engine: EngineKind,
    font_path: String,
) -> Result<String, String> {
    deploy_custom_font_file(&game_dir, &engine, &font_path)
}

#[tauri::command]
async fn launch_with_locale(exe_path: String, le_proc_path: Option<String>) -> Result<String, String> {
    let exe = std::path::Path::new(&exe_path);
    if !exe.exists() {
        return Err(format!("游戏主程序不存在: {exe_path}"));
    }
    let cwd = exe.parent().unwrap_or_else(|| std::path::Path::new("."));

    // 优先使用传入的 LEProc.exe，其次检查主程序同目录的 LocaleEmulator/LEProc.exe
    let self_dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.to_path_buf()))
        .unwrap_or_else(|| std::path::PathBuf::from("."));

    let le_candidate = le_proc_path
        .filter(|s| !s.trim().is_empty())
        .map(std::path::PathBuf::from)
        .filter(|p| p.exists())
        .or_else(|| {
            [
                self_dir.join("LEProc.exe"),
                self_dir.join("LocaleEmulator").join("LEProc.exe"),
            ]
            .into_iter()
            .find(|p| p.exists())
        });

    if let Some(le) = le_candidate {
        std::process::Command::new(&le)
            .args(["-run", &exe_path])
            .current_dir(cwd)
            .spawn()
            .map_err(|e| format!("通过 LEProc 启动失败: {e}"))?;
        return Ok(format!("已通过 LocaleEmulator 启动：{exe_path}"));
    }

    Err("未找到 LEProc.exe。请指定本机 LocaleEmulator 的 LEProc.exe 路径，或将其放在 TC-Next 同目录下。".to_string())
}

#[tauri::command]
async fn get_debug_logs(
    state: State<'_, Arc<AppSharedState>>,
) -> Result<Vec<debug_log::DebugLogEntry>, String> {
    Ok(state.logger.snapshot())
}

#[tauri::command]
async fn clear_debug_logs(state: State<'_, Arc<AppSharedState>>) -> Result<(), String> {
    state.logger.clear();
    Ok(())
}

#[tauri::command]
async fn get_debug_enabled(state: State<'_, Arc<AppSharedState>>) -> Result<bool, String> {
    Ok(state.logger.is_enabled())
}

#[tauri::command]
async fn set_debug_enabled(
    app: tauri::AppHandle,
    state: State<'_, Arc<AppSharedState>>,
    enabled: bool,
    game_dir: Option<String>,
) -> Result<bool, String> {
    state.logger.set_enabled(enabled);
    if let Some(gd) = game_dir {
        let sub_dir = std::path::Path::new(&gd).join(".tcnext");
        if sub_dir.exists() {
            let flag = sub_dir.join("debug_enabled");
            if enabled {
                let _ = std::fs::write(&flag, "1");
            } else {
                let _ = std::fs::remove_file(&flag);
            }
        }
    }
    if enabled {
        state.logger.info(
            Some(&app),
            "DEBUG",
            format!(
                "诊断模式已开启（实时日志落盘至 {}）",
                state.logger.log_file_path().display()
            ),
        );
    }
    Ok(enabled)
}

#[tauri::command]
async fn log_frontend_error(
    app: tauri::AppHandle,
    state: State<'_, Arc<AppSharedState>>,
    message: String,
) -> Result<(), String> {
    state.logger.error(Some(&app), "FRONTEND", message);
    Ok(())
}

#[tauri::command]
async fn get_diagnostic_report(
    state: State<'_, Arc<AppSharedState>>,
    game_dir: Option<String>,
    engine_label: Option<String>,
    tracked_pid: Option<u32>,
) -> Result<String, String> {
    let ws_port = state.ws_port.load(Ordering::Relaxed);
    let http_port = state.http_port.load(Ordering::Relaxed);
    let client = state.connected_client.read().await.clone();
    let engine = state.connected_engine.read().await.clone();
    let active_gid = state.active_game_id.read().await.clone();
    let cfg = state.config.read().await.clone();
    let active_model = cfg
        .llm_profiles
        .iter()
        .find(|p| p.id == cfg.active_llm_id)
        .or_else(|| cfg.llm_profiles.first())
        .map(|p| format!("{} ({}, key_set={})", p.model, p.base_url, !p.api_key.trim().is_empty()))
        .unwrap_or_else(|| "none".to_string());
    let provider_summary = format!("{:?} | {} -> {} | {}", cfg.active_provider, cfg.source_lang, cfg.target_lang, active_model);

    Ok(debug_log::build_diagnostic_report(
        &state.logger,
        &state.app_data_dir,
        ws_port,
        http_port,
        client.as_deref(),
        engine.as_deref(),
        &active_gid,
        &provider_summary,
        game_dir.as_deref(),
        engine_label.as_deref(),
        tracked_pid,
    ))
}

#[tauri::command]
async fn launch_and_track_game(
    app: tauri::AppHandle,
    state: State<'_, Arc<AppSharedState>>,
    exe_path: String,
) -> Result<u32, String> {
    let exe = std::path::Path::new(&exe_path);
    if !exe.exists() {
        let msg = format!("游戏主程序不存在: {exe_path}");
        state.logger.error(Some(&app), "LAUNCH", &msg);
        return Err(msg);
    }
    let cwd = exe.parent().unwrap_or_else(|| std::path::Path::new("."));
    let child = std::process::Command::new(&exe_path)
        .current_dir(cwd)
        .spawn()
        .map_err(|e| {
            let msg = format!("启动游戏失败: {e}");
            state.logger.error(Some(&app), "LAUNCH", &msg);
            msg
        })?;
    let pid = child.id();
    state.logger.info(
        Some(&app),
        "LAUNCH",
        format!("已拉起游戏进程: pid={pid}, exe={exe_path}"),
    );
    Ok(pid)
}

#[tauri::command]
async fn export_offline_patch(
    state: State<'_, Arc<AppSharedState>>,
    game_dir: String,
    game_id: String,
    engine: EngineKind,
) -> Result<(usize, String), String> {
    let target_lang = state.config.read().await.target_lang.clone();
    let dict = state.cache.export_json(&game_id, &target_lang)?;
    let count = dict.len();
    let json_text = serde_json::to_string(&dict).map_err(|e| e.to_string())?;

    let root = std::path::PathBuf::from(&game_dir);
    let dict_path = match engine {
        EngineKind::RpgMakerMv => {
            let base = root.join("www").join("js").join("plugins");
            std::fs::create_dir_all(&base).map_err(|e| format!("创建插件目录失败: {e}"))?;
            let p = base.join("tc_next_dict.json");
            std::fs::write(&p, &json_text).map_err(|e| format!("写入离线字典失败: {e}"))?;
            p
        }
        EngineKind::RpgMakerMz => {
            let base = root.join("js").join("plugins");
            std::fs::create_dir_all(&base).map_err(|e| format!("创建插件目录失败: {e}"))?;
            let p = base.join("tc_next_dict.json");
            std::fs::write(&p, &json_text).map_err(|e| format!("写入离线字典失败: {e}"))?;
            p
        }
        EngineKind::UnityMono | EngineKind::UnityIl2cpp => {
            // 同步导出 XUnity.AutoTranslator 原生离线字典 (orig=trans) + JSON 备份
            let xuat_text_dir = root
                .join("BepInEx")
                .join("Translation")
                .join(&target_lang)
                .join("Text");
            std::fs::create_dir_all(&xuat_text_dir)
                .map_err(|e| format!("创建 XUAT 离线目录失败: {e}"))?;
            let mut lines = Vec::with_capacity(dict.len());
            for (k, v) in &dict {
                let ek = k.replace('\\', "\\\\").replace('\n', "\\n").replace('=', "\\=");
                let ev = v.replace('\\', "\\\\").replace('\n', "\\n").replace('=', "\\=");
                lines.push(format!("{ek}={ev}"));
            }
            let xuat_file = xuat_text_dir.join("_TCNextPretranslated.txt");
            std::fs::write(&xuat_file, lines.join("\r\n"))
                .map_err(|e| format!("写入 XUAT 离线字典失败: {e}"))?;

            let plugins_dir = root.join("BepInEx").join("plugins");
            let _ = std::fs::create_dir_all(&plugins_dir);
            let _ = std::fs::write(plugins_dir.join("tc_next_dict.json"), &json_text);
            xuat_file
        }
        EngineKind::RenpyPy2 | EngineKind::RenpyPy3 => {
            let base = root.join("game");
            std::fs::create_dir_all(&base).map_err(|e| format!("创建 game 目录失败: {e}"))?;
            let p = base.join("tc_next_dict.json");
            std::fs::write(&p, &json_text).map_err(|e| format!("写入离线字典失败: {e}"))?;
            p
        }
        _ => {
            let base = root.join(".tcnext");
            std::fs::create_dir_all(&base).map_err(|e| format!("创建 .tcnext 目录失败: {e}"))?;
            let p = base.join("tc_next_dict.json");
            std::fs::write(&p, &json_text).map_err(|e| format!("写入离线字典失败: {e}"))?;
            p
        }
    };
    Ok((count, dict_path.to_string_lossy().to_string()))
}

#[tauri::command]
async fn backup_saves(save_dir: String) -> Result<String, String> {
    backup_save_directory(&save_dir)
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct ScanSummary {
    texts: Vec<String>,
    total: usize,
    cached_count: usize,
    missing_count: usize,
    source: String,
}

#[tauri::command]
async fn scan_static_texts(
    state: State<'_, Arc<AppSharedState>>,
    game_dir: String,
    exe_path: Option<String>,
    engine: Option<EngineKind>,
    game_id: Option<String>,
) -> Result<ScanSummary, String> {
    state.agent_cancel.store(false, Ordering::Relaxed);
    let gid = game_id.unwrap_or_else(|| compute_game_id(std::path::Path::new(&game_dir)));
    let target_lang = state.config.read().await.target_lang.clone();

    let scan_game_dir = game_dir.clone();
    let scan_exe = exe_path.clone();
    let scan_engine = engine.clone();
    let static_res = tokio::select! {
        res = tokio::task::spawn_blocking(move || {
            extract_game_static_texts(&scan_game_dir, scan_exe.as_deref(), scan_engine.as_ref())
        }) => {
            res.map_err(|e| format!("扫描线程异常: {e}"))?
        }
        _ = state.agent_cancel_notify.notified() => {
            return Err("CANCELLED".to_string());
        }
    };
    if state.agent_cancel.load(Ordering::Relaxed) {
        return Err("CANCELLED".to_string());
    }

    let (mut texts, source) = match static_res {
        Ok(list) => (list, "static".to_string()),
        Err(err) if err.starts_with("PACKED_NEEDS_RUNTIME:") => {
            // 若封包游戏已启动并连上 WS 桥接，直接通过游戏内透明虚拟文件系统提取全量文本！
            let tx_opt = state.client_tx.read().await.clone();
            if let Some(tx) = tx_opt {
                let (os_tx, os_rx) = tokio::sync::oneshot::channel::<Vec<String>>();
                if let Ok(mut guard) = state.runtime_scan_tx.lock() {
                    *guard = Some(os_tx);
                }
                let rpc = json!({
                    "id": Uuid::new_v4().to_string(),
                    "method": "scan.extractAllData",
                    "params": {}
                });
                let _ = tx.send(rpc.to_string());
                tokio::select! {
                    res = tokio::time::timeout(std::time::Duration::from_secs(20), os_rx) => {
                        if state.agent_cancel.load(Ordering::Relaxed) {
                            return Err("CANCELLED".to_string());
                        }
                        match res {
                            Ok(Ok(runtime_texts)) if !runtime_texts.is_empty() => {
                                (runtime_texts, "runtime_packed".to_string())
                            }
                            _ => return Err(err.trim_start_matches("PACKED_NEEDS_RUNTIME:").trim().to_string()),
                        }
                    }
                    _ = state.agent_cancel_notify.notified() => {
                        if let Ok(mut guard) = state.runtime_scan_tx.lock() {
                            guard.take();
                        }
                        return Err("CANCELLED".to_string());
                    }
                }
            } else {
                return Err(err.trim_start_matches("PACKED_NEEDS_RUNTIME:").trim().to_string());
            }
        }
        Err(e) => return Err(e),
    };

    let cfg_read = state.config.read().await;
    let source_lang = cfg_read.source_lang.clone();
    drop(cfg_read);

    // 过滤掉技术噪声（路径/日志/资源名）以及本身已是目标语言（如已翻中文）的词条，不占扫描待翻队列
    texts.retain(|t| {
        !translator::is_non_translatable_tech_string(t)
            && !translator::is_already_target_language(t, &source_lang, &target_lang)
    });

    let existing = state.cache.export_json(&gid, &target_lang).unwrap_or_default();
    let total = texts.len();
    let cached_count = texts.iter().filter(|t| existing.contains_key(t.as_str())).count();
    let missing_count = total.saturating_sub(cached_count);

    Ok(ScanSummary {
        texts,
        total,
        cached_count,
        missing_count,
        source,
    })
}

#[tauri::command]
async fn cancel_pretranslate(state: State<'_, Arc<AppSharedState>>) -> Result<(), String> {
    state
        .pretranslate_cancel
        .store(true, std::sync::atomic::Ordering::Relaxed);
    Ok(())
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct PretranslateSummary {
    done: usize,
    total: usize,
    failed: usize,
    cancelled: bool,
}

#[tauri::command]
async fn pretranslate_static_texts(
    app: tauri::AppHandle,
    state: State<'_, Arc<AppSharedState>>,
    game_id: String,
    texts: Vec<String>,
) -> Result<PretranslateSummary, String> {
    state
        .pretranslate_cancel
        .store(false, std::sync::atomic::Ordering::Relaxed);

    let config = state.config.read().await.clone();
    let target_lang = config.target_lang.clone();
    let active_profile = config
        .llm_profiles
        .iter()
        .find(|p| p.id == config.active_llm_id)
        .or_else(|| config.llm_profiles.first());

    let batch_size = active_profile.map(|p| p.batch_size.clamp(1, 60)).unwrap_or(30);
    let configured_concurrency = active_profile
        .map(|p| p.concurrency.clamp(1, 24))
        .unwrap_or(6);
    // 免费 Bing/Google 通道支持最高 5 并发，大模型按用户配置最高 24 并发
    let concurrency = match config.active_provider {
        models::ProviderKind::OpenaiCompatible => configured_concurrency,
        _ => configured_concurrency.min(5),
    };

    let existing = state.cache.export_json(&game_id, &target_lang).unwrap_or_default();
    let missing: Vec<String> = texts
        .into_iter()
        .filter(|t| {
            !existing.contains_key(t.as_str())
                && !translator::is_already_target_language(t, &config.source_lang, &target_lang)
        })
        .collect();

    let total = missing.len();
    if total == 0 {
        return Ok(PretranslateSummary {
            done: 0,
            total: 0,
            failed: 0,
            cancelled: false,
        });
    }

    // 按条数上限 + 字符预算动态分批（既能让大量短 UI 词条高速打包，又避免超长剧情触发输出截断）
    let char_budget = match config.active_provider {
        models::ProviderKind::OpenaiCompatible => 3200usize,
        models::ProviderKind::GoogleFree => 2200usize,
        models::ProviderKind::BingFree => 900usize,
    };
    let mut batches: Vec<Vec<String>> = Vec::new();
    let mut cur_batch: Vec<String> = Vec::new();
    let mut cur_chars = 0usize;
    for s in missing {
        let len = s.chars().count() + 6;
        if !cur_batch.is_empty() && (cur_batch.len() >= batch_size || cur_chars + len > char_budget) {
            batches.push(cur_batch);
            cur_batch = Vec::new();
            cur_chars = 0;
        }
        cur_chars += len;
        cur_batch.push(s);
    }
    if !cur_batch.is_empty() {
        batches.push(cur_batch);
    }

    let provider_label = format!("{:?}", config.active_provider);
    let sem = Arc::new(tokio::sync::Semaphore::new(concurrency));
    let done_counter = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let failed_counter = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let shared_state = state.inner().clone();

    let mut handles = Vec::new();
    for chunk_vec in batches {
        if shared_state
            .pretranslate_cancel
            .load(std::sync::atomic::Ordering::Relaxed)
        {
            break;
        }
        let permit = sem
            .clone()
            .acquire_owned()
            .await
            .map_err(|e| format!("并发调度失败: {e}"))?;
        if shared_state
            .pretranslate_cancel
            .load(std::sync::atomic::Ordering::Relaxed)
        {
            drop(permit);
            break;
        }

        let cfg_c = config.clone();
        let st_c = shared_state.clone();
        let app_c = app.clone();
        let gid_c = game_id.clone();
        let tl_c = target_lang.clone();
        let prov_c = provider_label.clone();
        let done_c = done_counter.clone();
        let fail_c = failed_counter.clone();

        handles.push(tokio::spawn(async move {
            let _permit = permit;
            if st_c
                .pretranslate_cancel
                .load(std::sync::atomic::Ordering::Relaxed)
            {
                return;
            }
            match translator::translate_batch(&st_c.http, &cfg_c, &chunk_vec).await {
                Ok(out) => {
                    let now_ts = chrono::Local::now().format("%H:%M:%S").to_string();
                    let mut to_cache = Vec::with_capacity(out.len());
                    let mut fresh_entries = Vec::with_capacity(out.len());
                    let mut last_sample = String::new();
                    for (i, trans) in out.into_iter().enumerate() {
                        let src = &chunk_vec[i];
                        if !translator::is_llm_refusal(src, &trans) {
                            to_cache.push((src.clone(), trans.clone()));
                            fresh_entries.push(models::TranslationEntry {
                                source: src.clone(),
                                translated: trans.clone(),
                                provider: prov_c.clone(),
                                cached: false,
                                timestamp: now_ts.clone(),
                            });
                            last_sample = trans;
                        }
                    }
                    let _ = st_c.cache.put_batch(&gid_c, &tl_c, &prov_c, &to_cache);
                    if !fresh_entries.is_empty() {
                        let _ = app_c.emit("translation:batch", &fresh_entries);
                    }
                    let d = done_c.fetch_add(chunk_vec.len(), Ordering::Relaxed) + chunk_vec.len();
                    let f = fail_c.load(Ordering::Relaxed);
                    let _ = app_c.emit(
                        "pretranslate:progress",
                        json!({ "done": d, "total": total, "failed": f, "sample": last_sample }),
                    );
                }
                Err(err) => {
                    let f = fail_c.fetch_add(chunk_vec.len(), Ordering::Relaxed) + chunk_vec.len();
                    let d = done_c.load(Ordering::Relaxed);
                    let _ = app_c.emit("translation:error", err);
                    let _ = app_c.emit(
                        "pretranslate:progress",
                        json!({ "done": d, "total": total, "failed": f }),
                    );
                }
            }
        }));
    }

    for h in handles {
        let _ = h.await;
    }

    let done = done_counter.load(Ordering::Relaxed);
    let failed = failed_counter.load(Ordering::Relaxed);
    let cancelled = shared_state
        .pretranslate_cancel
        .load(std::sync::atomic::Ordering::Relaxed);

    // 预翻译完成后，如果游戏已连接，自动把最新整库缓存推送给游戏端生效！
    if done > 0 {
        if let Some(tx) = state.client_tx.read().await.clone() {
            if let Ok(full_dict) = state.cache.export_json(&game_id, &target_lang) {
                let _ = tx.send(
                    json!({
                        "id": "bulk_cache_after_pretranslate",
                        "method": "text.bulkCache",
                        "params": { "dict": full_dict }
                    })
                    .to_string(),
                );
            }
        }
    }

    Ok(PretranslateSummary {
        done,
        total,
        failed,
        cancelled,
    })
}

#[tauri::command]
async fn send_modifier_command(
    state: State<'_, Arc<AppSharedState>>,
    method: String,
    params: Value,
) -> Result<(), String> {
    let tx_guard = state.client_tx.read().await;
    let tx = tx_guard
        .as_ref()
        .ok_or_else(|| "当前没有已连接的游戏客户端".to_string())?;
    let payload = json!({
        "id": Uuid::new_v4().to_string(),
        "method": method,
        "params": params
    });
    tx.send(payload.to_string()).map_err(|e| e.to_string())
}

#[tauri::command]
async fn export_dictionary(
    state: State<'_, Arc<AppSharedState>>,
    game_id: String,
    target_lang: String,
) -> Result<HashMap<String, String>, String> {
    state.cache.export_json(&game_id, &target_lang)
}

#[tauri::command]
async fn import_dictionary(
    state: State<'_, Arc<AppSharedState>>,
    game_id: String,
    target_lang: String,
    entries: HashMap<String, String>,
) -> Result<usize, String> {
    state.cache.import_json(&game_id, &target_lang, entries)
}

#[tauri::command]
async fn update_cached_entry(
    state: State<'_, Arc<AppSharedState>>,
    game_id: String,
    source: String,
    translated: String,
    target_lang: String,
) -> Result<(), String> {
    state
        .cache
        .put(&game_id, &source, &translated, &target_lang, "manual_edit")?;
    if let Some(tx) = state.client_tx.read().await.as_ref() {
        let _ = tx.send(
            json!({
                "id": Uuid::new_v4().to_string(),
                "method": "text.patchSingle",
                "params": { "source": source, "translated": translated }
            })
            .to_string(),
        );
    }
    Ok(())
}

#[tauri::command]
async fn clear_game_cache(
    state: State<'_, Arc<AppSharedState>>,
    game_id: String,
) -> Result<usize, String> {
    state.cache.clear_game(&game_id)
}

#[tauri::command]
async fn fetch_llm_models(
    state: State<'_, Arc<AppSharedState>>,
    base_url: String,
    api_key: String,
) -> Result<Vec<String>, String> {
    let base = base_url.trim().trim_end_matches('/');
    if base.is_empty() {
        return Err("请先填写 API Base URL".to_string());
    }
    let endpoint = format!("{base}/models");
    let mut req = state
        .http
        .get(&endpoint)
        .timeout(std::time::Duration::from_secs(15));
    if !api_key.trim().is_empty() {
        req = req.bearer_auth(api_key.trim());
    }
    let resp = req
        .send()
        .await
        .map_err(|e| format!("拉取模型列表失败 ({endpoint}): {e}"))?;
    let status = resp.status();
    if !status.is_success() {
        let txt = resp.text().await.unwrap_or_default();
        return Err(format!("模型列表接口返回 {status}: {txt}"));
    }
    let payload: Value = resp
        .json()
        .await
        .map_err(|e| format!("解析模型列表 JSON 失败: {e}"))?;

    let mut models: Vec<String> = Vec::new();
    // 1. 标准 OpenAI 兼容格式: { "data": [ { "id": "..." } ] }
    if let Some(arr) = payload.get("data").and_then(|v| v.as_array()) {
        for item in arr {
            if let Some(id) = item.get("id").and_then(|v| v.as_str()) {
                let id = id.trim();
                if !id.is_empty() {
                    models.push(id.to_string());
                }
            }
        }
    }
    // 2. 兼容 Ollama / 非标准格式: { "models": [ { "name": "..." } ] }
    if models.is_empty() {
        if let Some(arr) = payload.get("models").and_then(|v| v.as_array()) {
            for item in arr {
                if let Some(id) = item
                    .get("id")
                    .or_else(|| item.get("name"))
                    .and_then(|v| v.as_str())
                {
                    let id = id.trim();
                    if !id.is_empty() {
                        models.push(id.to_string());
                    }
                }
            }
        }
    }
    models.sort();
    models.dedup();
    if models.is_empty() {
        return Err("接口返回成功，但未在响应中解析到可用模型 ID".to_string());
    }
    Ok(models)
}

#[tauri::command]
async fn cancel_agent_task(
    app: tauri::AppHandle,
    state: State<'_, Arc<AppSharedState>>,
) -> Result<(), String> {
    state.agent_cancel.store(true, Ordering::Relaxed);
    state.agent_cancel_notify.notify_waiters();
    if let Ok(mut guard) = state.runtime_scan_tx.lock() {
        let _ = guard.take();
    }
    state
        .logger
        .info(Some(&app), "AGENT", "用户手动停止当前扫描 / Agent 任务");
    Ok(())
}

/// 勘探 Agent：从扫描文本或已缓存文本中自动提取本游戏专有名词术语表与人设摘要，并自动合并保存
#[tauri::command]
async fn agent_extract_glossary(
    state: State<'_, Arc<AppSharedState>>,
    game_id: String,
    texts: Vec<String>,
) -> Result<agent::GlossaryExtractResult, String> {
    state.agent_cancel.store(false, Ordering::Relaxed);
    let config = state.config.read().await.clone();
    let source_texts = if texts.is_empty() {
        let dict = state
            .cache
            .export_json(&game_id, &config.target_lang)
            .unwrap_or_default();
        dict.into_keys().collect::<Vec<_>>()
    } else {
        texts
    };

    let res = agent::run_glossary_extraction_agent(
        &state.http,
        &config,
        &source_texts,
        &state.agent_cancel,
        &state.agent_cancel_notify,
    )
    .await?;
    if !res.glossary.is_empty() {
        let mut cfg_w = state.config.write().await;
        for (k, v) in &res.glossary {
            cfg_w.glossary.entry(k.clone()).or_insert_with(|| v.clone());
        }
        if let Ok(json_str) = serde_json::to_string_pretty(&*cfg_w) {
            let _ = std::fs::write(&state.config_path, json_str);
        }
    }
    Ok(res)
}

/// 规则质检：纯 Rust 毫秒级扫描本游戏缓存中的残留假名、术语不统一、控制符损坏与拒答残留
#[tauri::command]
async fn agent_audit_cache(
    state: State<'_, Arc<AppSharedState>>,
    game_id: String,
) -> Result<agent::AuditSummary, String> {
    let cfg = state.config.read().await.clone();
    let dict = state.cache.export_json(&game_id, &cfg.target_lang)?;
    Ok(agent::audit_cached_translations(
        &dict,
        &cfg.glossary,
        &cfg.source_lang,
        &cfg.target_lang,
    ))
}

/// 审校 Agent：仅对质检筛出的异常词条执行定向重译与统一术语修复，并实时推送至游戏端（支持即时手动停止）
#[tauri::command]
async fn agent_fix_audited(
    app: tauri::AppHandle,
    state: State<'_, Arc<AppSharedState>>,
    game_id: String,
    issues: Vec<agent::AuditIssue>,
) -> Result<serde_json::Value, String> {
    state.agent_cancel.store(false, Ordering::Relaxed);
    let cfg = state.config.read().await.clone();
    let (fixed_pairs, cancelled) = agent::run_qa_fix_agent(
        &state.http,
        &cfg,
        &issues,
        &state.agent_cancel,
        &state.agent_cancel_notify,
    )
    .await?;
    let count = state
        .cache
        .put_batch(&game_id, &cfg.target_lang, "AgentQA", &fixed_pairs)?;

    if count > 0 {
        let now_ts = chrono::Local::now().format("%H:%M:%S").to_string();
        let fresh: Vec<models::TranslationEntry> = fixed_pairs
            .iter()
            .map(|(s, t)| models::TranslationEntry {
                source: s.clone(),
                translated: t.clone(),
                provider: "AgentQA".to_string(),
                cached: false,
                timestamp: now_ts.clone(),
            })
            .collect();
        let _ = app.emit("translation:batch", &fresh);

        if let Some(tx) = state.client_tx.read().await.clone() {
            if let Ok(full_dict) = state.cache.export_json(&game_id, &cfg.target_lang) {
                let _ = tx.send(
                    json!({
                        "id": "bulk_cache_after_qa",
                        "method": "text.bulkCache",
                        "params": { "dict": full_dict }
                    })
                    .to_string(),
                );
            }
        }
    }
    Ok(json!({ "fixed": count, "cancelled": cancelled }))
}

/// 独立二阶段 AI 润色：使用独立的「润色/审校专用模型」（未配置时跟随主模型）对当前游戏已缓存对话进行文学润色，每批落盘并支持随时停止
#[tauri::command]
async fn agent_polish_cache(
    app: tauri::AppHandle,
    state: State<'_, Arc<AppSharedState>>,
    game_id: String,
    max_entries: Option<usize>,
) -> Result<agent::PolishSummary, String> {
    state.agent_cancel.store(false, Ordering::Relaxed);
    let cfg = state.config.read().await.clone();
    let profile = agent::resolve_agent_profile(&cfg)?;
    let dict = state.cache.export_json(&game_id, &cfg.target_lang)?;

    // 优先润色有意义的对话/叙述句（长度 >= 6 字符，跳过单字 UI 标签），保留稳定顺序
    let limit = max_entries.unwrap_or(500).clamp(1, 5000);
    let mut targets: Vec<(String, String)> = dict
        .into_iter()
        .filter(|(src, dst)| src.chars().count() >= 6 && !dst.trim().is_empty())
        .collect();
    targets.sort_by(|a, b| b.0.len().cmp(&a.0.len()));
    targets.truncate(limit);

    let total = targets.len();
    if total == 0 {
        return Ok(agent::PolishSummary {
            polished: 0,
            total: 0,
            cancelled: false,
            model_used: profile.model,
        });
    }

    let mut polished_total = 0usize;
    let mut done_total = 0usize;
    let mut cancelled = false;
    let batch_sz = profile.batch_size.clamp(8, 24);

    for chunk in targets.chunks(batch_sz) {
        if state.agent_cancel.load(Ordering::Relaxed) {
            cancelled = true;
            break;
        }
        match agent::polish_batch_once(
            &state.http,
            &cfg,
            chunk,
            &state.agent_cancel,
            &state.agent_cancel_notify,
        )
        .await
        {
            Ok(pairs) => {
                done_total += chunk.len();
                if !pairs.is_empty() {
                    let saved = state
                        .cache
                        .put_batch(&game_id, &cfg.target_lang, "AgentPolish", &pairs)
                        .unwrap_or(0);
                    polished_total += saved;
                    let now_ts = chrono::Local::now().format("%H:%M:%S").to_string();
                    let fresh: Vec<models::TranslationEntry> = pairs
                        .iter()
                        .map(|(s, t)| models::TranslationEntry {
                            source: s.clone(),
                            translated: t.clone(),
                            provider: format!("Polish({})", profile.model),
                            cached: false,
                            timestamp: now_ts.clone(),
                        })
                        .collect();
                    let _ = app.emit("translation:batch", &fresh);
                }
                let _ = app.emit(
                    "agent:polishProgress",
                    json!({ "done": done_total, "total": total, "polished": polished_total }),
                );
            }
            Err(e) if e == "CANCELLED" => {
                cancelled = true;
                break;
            }
            Err(e) => return Err(e),
        }
    }

    if polished_total > 0 {
        if let Some(tx) = state.client_tx.read().await.clone() {
            if let Ok(full_dict) = state.cache.export_json(&game_id, &cfg.target_lang) {
                let _ = tx.send(
                    json!({
                        "id": "bulk_cache_after_polish",
                        "method": "text.bulkCache",
                        "params": { "dict": full_dict }
                    })
                    .to_string(),
                );
            }
        }
    }

    Ok(agent::PolishSummary {
        polished: polished_total,
        total,
        cancelled,
        model_used: profile.model,
    })
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    fn cli_arg_val(flag: &str) -> Option<String> {
        let mut args = std::env::args().skip(1);
        while let Some(a) = args.next() {
            if a == flag {
                return args.next();
            }
        }
        None
    }

    if let Some(ppid) = cli_arg_val("--parent-pid").and_then(|s| s.parse::<u32>().ok()) {
        #[cfg(target_os = "windows")]
        std::thread::spawn(move || {
            #[link(name = "kernel32")]
            extern "system" {
                fn OpenProcess(access: u32, inherit: i32, pid: u32) -> *mut core::ffi::c_void;
                fn WaitForSingleObject(handle: *mut core::ffi::c_void, ms: u32) -> u32;
            }
            unsafe {
                let h = OpenProcess(0x00100000, 0, ppid);
                if !h.is_null() {
                    WaitForSingleObject(h, 0xFFFFFFFF);
                    std::process::exit(0);
                }
            }
        });
        #[cfg(not(target_os = "windows"))]
        let _ = ppid;
    }

    let preferred_port: u16 = cli_arg_val("--port")
        .and_then(|s| s.parse().ok())
        .unwrap_or(28765);

    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .setup(move |app| {
            let exe_dir = std::env::current_exe()
                .ok()
                .and_then(|p| p.parent().map(|d| d.to_path_buf()));
            let is_portable = exe_dir
                .as_ref()
                .map(|d| d.join("portable").exists())
                .unwrap_or(false)
                || std::env::args().any(|a| a == "--portable");

            let app_data = if is_portable {
                exe_dir.unwrap_or_else(|| std::env::temp_dir().join("tc-next"))
            } else {
                let local_data = exe_dir.as_ref().map(|d| d.join("tc_data"));
                let writable_local = local_data.as_ref().and_then(|dir| {
                    if std::fs::create_dir_all(dir).is_ok() {
                        let probe = dir.join(".tc_write_probe");
                        if std::fs::write(&probe, b"1").is_ok() {
                            let _ = std::fs::remove_file(&probe);
                            return Some(dir.clone());
                        }
                    }
                    None
                });
                writable_local.unwrap_or_else(|| {
                    app.path()
                        .app_data_dir()
                        .unwrap_or_else(|_| std::env::temp_dir().join("tc-next"))
                })
            };
            let cache = Arc::new(
                TranslationCache::open(app_data.join("cache.sqlite")).expect("open sqlite cache"),
            );
            let config_path = app_data.join("config.json");
            let mut initial_config: TranslatorConfig = std::fs::read_to_string(&config_path)
                .ok()
                .and_then(|s| serde_json::from_str(&s).ok())
                .unwrap_or_default();
            // 当内置默认提示词模板更新时自动迁移，不覆盖用户自定义提示词
            let mut config_migrated = false;
            for prof in &mut initial_config.llm_profiles {
                let trimmed = prof.system_prompt.trim();
                if trimmed.is_empty()
                    || models::LEGACY_DEFAULT_PROMPT_PREFIXES
                        .iter()
                        .any(|prefix| trimmed.starts_with(prefix))
                {
                    if prof.system_prompt != models::DEFAULT_OPTIMIZED_SYSTEM_PROMPT {
                        prof.system_prompt = models::DEFAULT_OPTIMIZED_SYSTEM_PROMPT.to_string();
                        config_migrated = true;
                    }
                }
            }
            if config_migrated {
                if let Ok(json_str) = serde_json::to_string_pretty(&initial_config) {
                    let _ = std::fs::write(&config_path, json_str);
                }
            }
            let auth_token_path = app_data.join("auth_token");
            let auth_token = std::fs::read_to_string(&auth_token_path)
                .ok()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| {
                    let tok = Uuid::new_v4().simple().to_string();
                    let _ = std::fs::create_dir_all(&app_data);
                    let _ = std::fs::write(&auth_token_path, &tok);
                    tok
                });

            let logger = Arc::new(debug_log::DebugLogger::new(&app_data));
            // 接管 Rust panic hook，确保任何底层 panic 都会带位置和堆栈写入诊断日志
            let panic_logger = logger.clone();
            std::panic::set_hook(Box::new(move |info| {
                let loc = info
                    .location()
                    .map(|l| format!("{}:{}:{}", l.file(), l.line(), l.column()))
                    .unwrap_or_else(|| "<unknown>".to_string());
                panic_logger.error(None, "PANIC", format!("Rust panic at {loc}: {info}"));
            }));
            let shared = Arc::new(AppSharedState {
                ws_port: std::sync::atomic::AtomicU16::new(0),
                http_port: std::sync::atomic::AtomicU16::new(0),
                auth_token,
                app_data_dir: app_data.clone(),
                config_path,
                config: RwLock::new(initial_config),
                cache,
                http: Client::builder()
                    .connect_timeout(std::time::Duration::from_secs(10))
                    .timeout(std::time::Duration::from_secs(45))
                    .pool_max_idle_per_host(32)
                    .tcp_keepalive(std::time::Duration::from_secs(30))
                    .build()
                    .expect("http client"),
                connected_client: RwLock::new(None),
                connected_engine: RwLock::new(None),
                active_game_id: RwLock::new("default".to_string()),
                client_tx: RwLock::new(None),
                mem_session: std::sync::Mutex::new(None),
                context_window: RwLock::new(Vec::new()),
                pretranslate_cancel: std::sync::atomic::AtomicBool::new(false),
                agent_cancel: std::sync::atomic::AtomicBool::new(false),
                agent_cancel_notify: Arc::new(tokio::sync::Notify::new()),
                runtime_scan_tx: std::sync::Mutex::new(None),
                logger: logger.clone(),
                in_flight: tokio::sync::Mutex::new(HashMap::new()),
                live_scene_epoch: std::sync::atomic::AtomicU64::new(1),
                live_translate_mode: std::sync::atomic::AtomicU8::new(0),
            });

            // 优先在窗口操作之前立刻监听 WS 与 XUAT HTTP 端口，使子体冷启动毫秒级可连通
            let handle = app.handle().clone();
            let handle_http = app.handle().clone();
            let shared_for_ws = shared.clone();
            let shared_for_http = shared.clone();
            let (port, http_port) = tauri::async_runtime::block_on(async move {
                let ws = start_ws_server(handle, shared_for_ws, preferred_port)
                    .await
                    .expect("start ws server");
                let http = start_xuat_http_server(handle_http, shared_for_http, 54322)
                    .await
                    .expect("start xuat http server");
                (ws, http)
            });
            shared.ws_port.store(port, Ordering::Relaxed);
            shared.http_port.store(http_port, Ordering::Relaxed);
            logger.info(
                Some(app.handle()),
                "BOOT",
                format!(
                    "TC-Next 启动就绪: wsPort={port}, httpPort={http_port}, dataDir={}, logFile={}",
                    app_data.display(),
                    logger.log_file_path().display()
                ),
            );
            app.manage(shared);

            if std::env::args().any(|a| a == "--minimized") {
                if let Some(win) = app.get_webview_window("main") {
                    let _ = win.minimize();
                }
            }
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            get_ws_status,
            get_live_translate_mode,
            set_live_translate_mode,
            get_config,
            update_config,
            test_translation,
            detect_game,
            mount_game_bridge,
            restore_game_bridge,
            send_modifier_command,
            export_dictionary,
            import_dictionary,
            update_cached_entry,
            clear_game_cache,
            list_processes,
            inject_dll,
            backup_saves,
            scan_static_texts,
            pretranslate_static_texts,
            cancel_pretranslate,
            mem_scan_first,
            mem_scan_next,
            mem_write,
            launch_ce,
            export_offline_patch,
            open_folder,
            get_app_data_path,
            get_subbody_host_exe,
            deploy_game_font,
            launch_with_locale,
            launch_and_track_game,
            get_debug_logs,
            clear_debug_logs,
            get_debug_enabled,
            set_debug_enabled,
            log_frontend_error,
            get_diagnostic_report,
            agent_extract_glossary,
            agent_audit_cache,
            agent_fix_audited,
            agent_polish_cache,
            cancel_agent_task,
            fetch_llm_models
        ])
        .run(tauri::generate_context!())
        .expect("error while running Trans Console (TC-Next)");
}
