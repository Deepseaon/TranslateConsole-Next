use crate::models::{DetectedGame, EngineKind};
use sha2::{Digest, Sha256};
use std::fs;
use std::path::{Path, PathBuf};

pub fn compute_game_id(game_dir: &Path) -> String {
    let mut hasher = Sha256::new();
    hasher.update(game_dir.to_string_lossy().as_bytes());
    hex::encode(hasher.finalize())[..12].to_string()
}

/// 探测 PE 可执行文件架构（x86 / x64）
fn detect_pe_arch(exe_path: &Path) -> String {
    let Ok(bytes) = fs::read(exe_path) else {
        return "unknown".to_string();
    };
    if bytes.len() < 0x40 || &bytes[0..2] != b"MZ" {
        return "unknown".to_string();
    }
    let pe_offset = u32::from_le_bytes([bytes[0x3c], bytes[0x3d], bytes[0x3e], bytes[0x3f]]) as usize;
    if bytes.len() < pe_offset + 6 || &bytes[pe_offset..pe_offset + 4] != b"PE\0\0" {
        return "unknown".to_string();
    }
    let machine = u16::from_le_bytes([bytes[pe_offset + 4], bytes[pe_offset + 5]]);
    match machine {
        0x8664 => "x64".to_string(),
        0x014c => "x86".to_string(),
        0xaa64 => "arm64".to_string(),
        _ => format!("0x{machine:04x}"),
    }
}

pub fn detect_game_from_exe(exe_path_str: &str) -> Result<DetectedGame, String> {
    let exe_path = PathBuf::from(exe_path_str);
    if !exe_path.exists() {
        return Err(format!("文件不存在: {exe_path_str}"));
    }
    let game_dir = exe_path
        .parent()
        .ok_or_else(|| "无法获取游戏目录".to_string())?;
    let game_name = exe_path
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "UnknownGame".to_string());

    let arch = detect_pe_arch(&exe_path);
    let mut conflicts = Vec::new();
    let mut warnings = Vec::new();
    let mut is_packed = false;
    let mut has_existing_hook = false;
    let mut save_dir: Option<String> = None;

    // 1. RPG Maker MZ (js/plugins.js + package.json)
    let mz_plugins = game_dir.join("js").join("plugins.js");
    // 2. RPG Maker MV (www/js/plugins.js)
    let mv_plugins = game_dir.join("www").join("js").join("plugins.js");
    if game_dir.join(".tcnext").exists() {
        has_existing_hook = true;
    }

    let engine = if mz_plugins.exists() {
        if game_dir.join("save").exists() {
            save_dir = Some(game_dir.join("save").to_string_lossy().to_string());
        }
        if let Ok(content) = fs::read_to_string(&mz_plugins) {
            if content.contains("TCNextBridge") {
                has_existing_hook = true;
            }
            if content.contains("JtJsonTranslationManager") || content.contains("mtool_translator") {
                conflicts.push("检测到游戏内已包含其他第三方翻译插件，可能与实时翻译冲突导致重复替换或乱码。".to_string());
            }
        }
        EngineKind::RpgMakerMz
    } else if mv_plugins.exists() {
        if game_dir.join("www").join("save").exists() {
            save_dir = Some(game_dir.join("www").join("save").to_string_lossy().to_string());
        }
        if let Ok(content) = fs::read_to_string(&mv_plugins) {
            if content.contains("TCNextBridge") {
                has_existing_hook = true;
            }
            if content.contains("JtJsonTranslationManager") || content.contains("mtool_translator") {
                conflicts.push("检测到游戏内已包含其他第三方翻译插件，可能与实时翻译冲突导致重复替换或乱码。".to_string());
            }
        }
        EngineKind::RpgMakerMv
    } else if game_dir.join("nw.dll").exists() || game_dir.join("nw.exe").exists() {
        is_packed = true;
        if game_dir.join("save").exists() {
            save_dir = Some(game_dir.join("save").to_string_lossy().to_string());
        } else if let Some(parent) = game_dir.parent() {
            if parent.join("save").exists() {
                save_dir = Some(parent.join("save").to_string_lossy().to_string());
            }
        }
        let exe_bak = PathBuf::from(format!("{}.tc_bak", exe_path.display()));
        let pkg_bak = game_dir.join("package.nw.tc_bak");
        if exe_bak.exists() || pkg_bak.exists() || game_dir.join(".tcnext").join("packed_target").exists() {
            has_existing_hook = true;
        }
        let has_embedded_zip = fs::read(&exe_path)
            .ok()
            .and_then(|b| find_embedded_zip_offset(&b))
            .is_some()
            || game_dir.join("package.nw").exists();
        if has_embedded_zip {
            warnings.push("检测到 NW.js 封包结构（内置 ZIP 归档），挂载时将无损备份原文件并直接向内置封包注入桥接插件，随时可一键无损还原。".to_string());
        } else {
            warnings.push("检测到 NW.js 结构但未发现明文 plugins.js 或标准 ZIP 封包，可能为 Enigma 虚拟封包，将尝试 CDP 运行时注入。".to_string());
        }
        EngineKind::RpgMakerPacked
    } else if game_dir.join("GameAssembly.dll").exists() {
        // Unity IL2CPP
        if game_dir
            .join("BepInEx")
            .join("plugins")
            .join("TCNextUnityIl2CppPlugin.dll")
            .exists()
        {
            has_existing_hook = true;
        }
        if !has_existing_hook && (game_dir.join("winhttp.dll").exists() || game_dir.join("BepInEx").exists()) {
            conflicts.push("目标目录已存在第三方 winhttp.dll 或 BepInEx，挂载时将仅投放插件不覆盖引导。".to_string());
        }
        EngineKind::UnityIl2cpp
    } else if game_dir.join("MonoBleedingEdge").exists()
        || game_dir.join(format!("{game_name}_Data")).join("Managed").exists()
    {
        // Unity Mono
        if game_dir
            .join("BepInEx")
            .join("plugins")
            .join("TCNextUnityPlugin.dll")
            .exists()
        {
            has_existing_hook = true;
        }
        if !has_existing_hook && (game_dir.join("winhttp.dll").exists() || game_dir.join("BepInEx").exists()) {
            conflicts.push("目标目录已存在第三方 winhttp.dll 或 BepInEx，挂载时将仅投放插件不覆盖引导。".to_string());
        }
        EngineKind::UnityMono
    } else if game_dir.join("renpy").exists() {
        // Ren'Py
        if game_dir.join("game").join("saves").exists() {
            save_dir = Some(game_dir.join("game").join("saves").to_string_lossy().to_string());
        }
        if game_dir.join("game").join("tc_next_hook.rpy").exists() {
            has_existing_hook = true;
        }
        let is_py3 = game_dir.join("lib").join("py3-windows-x86_64").exists()
            || game_dir.join("lib").join("py3-darwin-universal").exists();
        if is_py3 {
            EngineKind::RenpyPy3
        } else {
            EngineKind::RenpyPy2
        }
    } else if game_dir.join("Game.rgss3a").exists()
        || fs::read_to_string(game_dir.join("Game.ini"))
            .map(|s| s.contains("RGSS3"))
            .unwrap_or(false)
    {
        EngineKind::RpgMakerVxAce
    } else if game_dir.join("Game.rgss2a").exists()
        || fs::read_to_string(game_dir.join("Game.ini"))
            .map(|s| s.contains("RGSS2"))
            .unwrap_or(false)
    {
        EngineKind::RpgMakerVx
    } else if game_dir.join("Game.rgssad").exists()
        || fs::read_to_string(game_dir.join("Game.ini"))
            .map(|s| s.contains("RGSS1"))
            .unwrap_or(false)
    {
        EngineKind::RpgMakerXp
    } else if game_dir.join("Data").join("BasicData.wolf").exists()
        || game_dir.join("Data.wolf").exists()
        || game_dir.join("Data").join("BasicData").join("Game.dat").exists()
        || game_dir.join("Data").join("BasicData").join("SysDataBase.dat").exists()
        || (game_dir.join("GuruguruSMF4.dll").exists() && game_dir.join("Data").exists())
    {
        if game_dir.join("Save").exists() {
            save_dir = Some(game_dir.join("Save").to_string_lossy().to_string());
        } else if game_dir.join("Save_TCNext").exists() {
            save_dir = Some(game_dir.join("Save_TCNext").to_string_lossy().to_string());
        }
        let has_wolf_pack = game_dir.join("Data").join("BasicData.wolf").exists()
            || game_dir.join("Data.wolf").exists();
        is_packed = has_wolf_pack;
        warnings.push(
            "检测到 WOLF RPG Editor 引擎：将通过原生 Hook 实时拦截文本渲染、修复中文字体防乱码、隔离存档至 Save_TCNext 并支持全局倍速。".to_string(),
        );
        EngineKind::WolfRpg
    } else if game_dir.join("data.xp3").exists()
        || fs::read_dir(game_dir)
            .map(|rd| {
                rd.flatten()
                    .any(|e| e.path().extension().and_then(|x| x.to_str()) == Some("xp3"))
            })
            .unwrap_or(false)
    {
        if arch == "x64" {
            EngineKind::KirikiriZ
        } else {
            EngineKind::Kirikiri2
        }
    } else {
        EngineKind::Unknown
    };

    if matches!(engine, EngineKind::Unknown) {
        warnings.push("未能自动识别为 MV/MZ、Unity 或 Ren'Py，请检查是否选中了正确的游戏主程序。".to_string());
    }

    Ok(DetectedGame {
        exe_path: exe_path_str.to_string(),
        game_dir: game_dir.to_string_lossy().to_string(),
        game_id: compute_game_id(game_dir),
        game_name,
        engine,
        arch,
        is_packed,
        has_existing_hook,
        conflicts,
        warnings,
        save_dir,
    })
}

/// 为 RPG Maker MV/MZ 无损挂载桥接插件（自动备份 plugins.js.tc_bak）
pub fn mount_rpgmaker_plugin(game_dir: &str, engine: &EngineKind, ws_port: u16, auth_token: &str, plugin_source: &str) -> Result<String, String> {
    let base = match engine {
        EngineKind::RpgMakerMv => PathBuf::from(game_dir).join("www").join("js"),
        EngineKind::RpgMakerMz => PathBuf::from(game_dir).join("js"),
        _ => return Err("仅支持标准目录结构的 RPG Maker MV / MZ 挂载".to_string()),
    };

    let plugins_dir = base.join("plugins");
    let plugins_js = base.join("plugins.js");
    if !plugins_js.exists() {
        return Err(format!("未找到 {}", plugins_js.display()));
    }

    // 1. 备份原始 plugins.js
    let backup_js = base.join("plugins.js.tc_bak");
    if !backup_js.exists() {
        fs::copy(&plugins_js, &backup_js).map_err(|e| format!("备份 plugins.js 失败: {e}"))?;
    }

    // 2. 写入插件文件（注入当前 WS 端口、Token 与统一 gameId）
    fs::create_dir_all(&plugins_dir).map_err(|e| format!("创建 plugins 目录失败: {e}"))?;
    let game_id = compute_game_id(Path::new(game_dir));
    let rendered = plugin_source
        .replace("__TC_WS_PORT__", &ws_port.to_string())
        .replace("__TC_AUTH_TOKEN__", auth_token)
        .replace("__TC_GAME_ID__", &game_id);
    let target_plugin = plugins_dir.join("TCNextBridge.js");
    fs::write(&target_plugin, rendered).map_err(|e| format!("写入桥接插件失败: {e}"))?;

    // 3. 在 plugins.js 末尾追加插件条目（精确追踪 $plugins = [...] 的闭合括号，无视字符串或注释中的分号/括号）
    let raw_orig = fs::read_to_string(&plugins_js).map_err(|e| format!("读取 plugins.js 失败: {e}"))?;
    let orig = raw_orig.trim_start_matches('\u{feff}');
    if !orig.contains("TCNextBridge") {
        let entry_obj = r#"{"name":"TCNextBridge","status":true,"description":"Trans Console (TC-Next) Runtime Bridge","parameters":{}}"#;
        let close_pos = find_plugins_array_end(orig)
            .ok_or_else(|| "plugins.js 格式异常，未找到 $plugins 数组结尾 ']'".to_string())?;
        let before = orig[..close_pos].trim_end();
        let needs_comma = !before.ends_with('[') && !before.ends_with(',');
        let mut updated = orig.to_string();
        let insertion = if needs_comma {
            format!(",{entry_obj}")
        } else {
            entry_obj.to_string()
        };
        updated.insert_str(close_pos, &insertion);
        fs::write(&plugins_js, updated).map_err(|e| format!("更新 plugins.js 失败: {e}"))?;
    }

    Ok(target_plugin.to_string_lossy().to_string())
}

/// 在 NW.js 单文件 Game.exe（nw.exe + package.nw 拼接格式）或 package.nw 中查找内嵌 ZIP 的精确起始字节偏移
pub fn find_embedded_zip_offset(data: &[u8]) -> Option<usize> {
    if data.len() < 22 {
        return None;
    }
    let min_pos = data.len().saturating_sub(65557);
    let mut i = data.len() - 22;
    loop {
        if data[i] == 0x50 && data[i + 1] == 0x4B && data[i + 2] == 0x05 && data[i + 3] == 0x06 {
            let cd_size = u32::from_le_bytes([data[i + 12], data[i + 13], data[i + 14], data[i + 15]]) as usize;
            let cd_off = u32::from_le_bytes([data[i + 16], data[i + 17], data[i + 18], data[i + 19]]) as usize;
            if let Some(zip_start) = i.checked_sub(cd_size).and_then(|v| v.checked_sub(cd_off)) {
                if data.get(zip_start..zip_start + 4) == Some(b"PK\x03\x04") {
                    return Some(zip_start);
                }
            }
        }
        if i == min_pos {
            break;
        }
        i -= 1;
    }
    None
}

fn patch_plugins_js_content(raw_orig: &str) -> Result<String, String> {
    let orig = raw_orig.trim_start_matches('\u{feff}');
    if orig.contains("TCNextBridge") {
        return Ok(orig.to_string());
    }
    let entry_obj = r#"{"name":"TCNextBridge","status":true,"description":"Trans Console (TC-Next) Runtime Bridge","parameters":{}}"#;
    let close_pos = find_plugins_array_end(orig)
        .ok_or_else(|| "plugins.js 格式异常，未找到 $plugins 数组结尾 ']'".to_string())?;
    let before = orig[..close_pos].trim_end();
    let needs_comma = !before.ends_with('[') && !before.ends_with(',');
    let mut updated = orig.to_string();
    let insertion = if needs_comma {
        format!(",{entry_obj}")
    } else {
        entry_obj.to_string()
    };
    updated.insert_str(close_pos, &insertion);
    Ok(updated)
}

/// 无损挂载 NW.js 拼接 ZIP 单文件 Game.exe 或 package.nw：
/// 1. 备份原文件为 *.tc_bak（二次挂载总是基于干净备份重建）
/// 2. 保留 PE 前缀字节不变，仅向尾部 ZIP 注入 TCNextBridge.js 并更新 plugins.js
/// 3. 返回 Ok(Some(patched_path)) 表示封包注入成功；Ok(None) 表示非标准 ZIP 封包（可回退 CDP）
pub fn mount_nwjs_packed_zip(
    game_dir: &str,
    exe_path: Option<&str>,
    ws_port: u16,
    auth_token: &str,
    plugin_source: &str,
) -> Result<Option<String>, String> {
    use std::io::{Cursor, Read, Write};
    use zip::write::SimpleFileOptions;
    use zip::{CompressionMethod, ZipArchive, ZipWriter};

    let mut candidates = Vec::new();
    if let Some(ep) = exe_path {
        candidates.push(PathBuf::from(ep));
    }
    let root = Path::new(game_dir);
    for extra in ["package.nw", "Game.exe"] {
        let p = root.join(extra);
        if p.exists() && !candidates.contains(&p) {
            candidates.push(p);
        }
    }

    let game_id = compute_game_id(root);
    let rendered_bridge = plugin_source
        .replace("__TC_WS_PORT__", &ws_port.to_string())
        .replace("__TC_AUTH_TOKEN__", auth_token)
        .replace("__TC_GAME_ID__", &game_id);

    for target in candidates {
        if !target.exists() {
            continue;
        }
        let bak_path = PathBuf::from(format!("{}.tc_bak", target.display()));
        let source_path = if bak_path.exists() { &bak_path } else { &target };
        let Ok(raw) = fs::read(source_path) else {
            continue;
        };
        let Some(zip_start) = find_embedded_zip_offset(&raw) else {
            continue;
        };

        let pe_prefix = &raw[..zip_start];
        let zip_slice = &raw[zip_start..];
        let Ok(mut archive) = ZipArchive::new(Cursor::new(zip_slice)) else {
            continue;
        };

        // 定位封包内的 plugins.js（兼容 www/js/plugins.js 与 js/plugins.js）
        let mut plugins_entry_name: Option<String> = None;
        for idx in 0..archive.len() {
            if let Ok(ent) = archive.by_index(idx) {
                let norm = ent.name().replace('\\', "/");
                if norm.eq_ignore_ascii_case("www/js/plugins.js")
                    || norm.eq_ignore_ascii_case("js/plugins.js")
                {
                    plugins_entry_name = Some(ent.name().to_string());
                    break;
                }
            }
        }
        let Some(plugins_name) = plugins_entry_name else {
            continue;
        };

        // 先创建干净备份（若尚不存在）
        if !bak_path.exists() {
            fs::copy(&target, &bak_path)
                .map_err(|e| format!("备份封包文件 {} 失败: {e}", target.display()))?;
        }

        let bridge_entry_name = if plugins_name.to_ascii_lowercase().starts_with("www/") {
            "www/js/plugins/TCNextBridge.js".to_string()
        } else {
            "js/plugins/TCNextBridge.js".to_string()
        };

        let mut out_zip_buf = Vec::with_capacity(zip_slice.len() + rendered_bridge.len() + 4096);
        {
            let mut writer = ZipWriter::new(Cursor::new(&mut out_zip_buf));
            let text_opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);

            for idx in 0..archive.len() {
                let name = {
                    let ent = archive.by_index(idx).map_err(|e| format!("读取封包条目失败: {e}"))?;
                    ent.name().to_string()
                };
                if name.eq_ignore_ascii_case(&bridge_entry_name) {
                    continue;
                }
                if name == plugins_name {
                    let mut ent = archive.by_index(idx).map_err(|e| format!("读取 plugins.js 失败: {e}"))?;
                    let mut orig_js = String::new();
                    ent.read_to_string(&mut orig_js)
                        .map_err(|e| format!("解析封包内 plugins.js 失败: {e}"))?;
                    let patched_js = patch_plugins_js_content(&orig_js)?;
                    writer
                        .start_file(&plugins_name, text_opts)
                        .map_err(|e| format!("写入封包 plugins.js 失败: {e}"))?;
                    writer
                        .write_all(patched_js.as_bytes())
                        .map_err(|e| format!("写入封包 plugins.js 内容失败: {e}"))?;
                } else {
                    let ent = archive.by_index_raw(idx).map_err(|e| format!("读取原始封包条目失败: {e}"))?;
                    writer
                        .raw_copy_file(ent)
                        .map_err(|e| format!("复制封包条目 {} 失败: {e}", name))?;
                }
            }

            writer
                .start_file(&bridge_entry_name, text_opts)
                .map_err(|e| format!("写入封包 TCNextBridge.js 失败: {e}"))?;
            writer
                .write_all(rendered_bridge.as_bytes())
                .map_err(|e| format!("写入封包 TCNextBridge.js 内容失败: {e}"))?;
            writer
                .finish()
                .map_err(|e| format!("封装更新后的 NW.js ZIP 失败: {e}"))?;
        }

        let mut final_bytes = Vec::with_capacity(pe_prefix.len() + out_zip_buf.len());
        final_bytes.extend_from_slice(pe_prefix);
        final_bytes.extend_from_slice(&out_zip_buf);

        fs::write(&target, &final_bytes).map_err(|e| {
            format!(
                "写入已挂载的封包 {} 失败（请确认游戏已关闭，系统错误: {e}）",
                target.display()
            )
        })?;

        let sub_dir = root.join(".tcnext");
        let _ = fs::create_dir_all(&sub_dir);
        let _ = fs::write(sub_dir.join("packed_target"), target.to_string_lossy().as_bytes());
        return Ok(Some(target.to_string_lossy().to_string()));
    }

    Ok(None)
}

/// 一键无损还原 NW.js 封包 Game.exe / package.nw
pub fn restore_nwjs_packed_zip(game_dir: &str) -> Result<(), String> {
    let root = Path::new(game_dir);
    let mut restored_any = false;

    let marker = root.join(".tcnext").join("packed_target");
    let mut targets = Vec::new();
    if let Ok(recorded) = fs::read_to_string(&marker) {
        let p = PathBuf::from(recorded.trim());
        if !recorded.trim().is_empty() {
            targets.push(p);
        }
    }
    for name in ["Game.exe", "package.nw"] {
        let p = root.join(name);
        if !targets.contains(&p) {
            targets.push(p);
        }
    }

    for target in targets {
        let bak = PathBuf::from(format!("{}.tc_bak", target.display()));
        if bak.exists() {
            fs::copy(&bak, &target).map_err(|e| {
                format!(
                    "还原 {} 失败（请先关闭正在运行的游戏进程，系统错误: {e}）",
                    target.display()
                )
            })?;
            let _ = fs::remove_file(&bak);
            restored_any = true;
        }
    }

    remove_game_subbody(game_dir)?;
    if !restored_any {
        // 即便没有磁盘备份（例如纯 CDP 模式），移除子体也算成功还原
    }
    Ok(())
}

fn find_plugins_array_end(src: &str) -> Option<usize> {
    // 跳过文件开头注释，定位到 `$plugins` 变量之后的第一个 `[`
    let anchor = src.find("$plugins").unwrap_or(0);
    let start_bracket = anchor + src[anchor..].find('[')?;
    let bytes = src.as_bytes();
    let mut i = start_bracket;
    let mut depth = 0usize;
    let mut in_str: Option<u8> = None;
    let mut escaped = false;
    while i < bytes.len() {
        let b = bytes[i];
        if let Some(q) = in_str {
            if escaped {
                escaped = false;
            } else if b == b'\\' {
                escaped = true;
            } else if b == q {
                in_str = None;
            }
            i += 1;
            continue;
        }
        // 跳过行注释 // ...
        if b == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'/' {
            i += 2;
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        // 跳过块注释 /* ... */
        if b == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'*' {
            i += 2;
            while i + 1 < bytes.len() && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                i += 1;
            }
            i += 2;
            continue;
        }
        match b {
            b'"' | b'\'' => in_str = Some(b),
            b'[' => depth += 1,
            b']' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return Some(i);
                }
            }
            _ => {}
        }
        i += 1;
    }
    None
}

/// 在游戏目录部署带完整 UI 的便携独立子体 (.tcnext/tc-next.exe + WebView2Loader.dll + portable + config.json + auth_token + cache.sqlite)
/// 使游戏无需开启主程序即可通过双击原版 exe 独立运行，并可随时打开子体界面修改配置与使用修改器
pub fn deploy_game_subbody(
    game_dir: &str,
    exe_path: Option<&str>,
    game_id: &str,
    auth_token: &str,
    config: &crate::models::TranslatorConfig,
    existing_dict: &std::collections::HashMap<String, String>,
) -> Result<String, String> {
    let sub_dir = PathBuf::from(game_dir).join(".tcnext");
    fs::create_dir_all(&sub_dir).map_err(|e| format!("创建子体目录 .tcnext 失败: {e}"))?;

    fn needs_copy(src: &Path, dst: &Path) -> bool {
        if !dst.exists() {
            return true;
        }
        match (fs::metadata(src), fs::metadata(dst)) {
            (Ok(sm), Ok(dm)) => sm.len() != dm.len() || sm.modified().ok() != dm.modified().ok(),
            _ => true,
        }
    }

    if let Ok(curr_exe) = std::env::current_exe() {
        if let Some(exe_name) = curr_exe.file_name() {
            let dst_exe = sub_dir.join(exe_name);
            if curr_exe != dst_exe && needs_copy(&curr_exe, &dst_exe) {
                let _ = fs::copy(&curr_exe, &dst_exe);
            }
        }
        if let Some(exe_dir) = curr_exe.parent() {
            let wv2 = exe_dir.join("WebView2Loader.dll");
            let dst_wv2 = sub_dir.join("WebView2Loader.dll");
            if wv2.exists() && wv2 != dst_wv2 && needs_copy(&wv2, &dst_wv2) {
                let _ = fs::copy(wv2, dst_wv2);
            }
            for cand in [
                exe_dir.join("tc-inject32.exe"),
                exe_dir.join("resources").join("tc-inject32.exe"),
            ] {
                let dst_inj = sub_dir.join("tc-inject32.exe");
                if cand.exists() && cand != dst_inj && needs_copy(&cand, &dst_inj) {
                    let _ = fs::copy(&cand, &dst_inj);
                    break;
                }
            }
        }
    }

    let _ = fs::write(sub_dir.join("portable"), "1");
    let _ = fs::write(sub_dir.join("auth_token"), auth_token);
    let _ = fs::write(sub_dir.join("game_id"), game_id);
    if let Some(ep) = exe_path {
        let _ = fs::write(sub_dir.join("host_exe"), ep);
    }
    if let Ok(cfg_json) = serde_json::to_string_pretty(config) {
        let _ = fs::write(sub_dir.join("config.json"), cfg_json);
    }

    if !existing_dict.is_empty() {
        if let Ok(sub_cache) = crate::cache::TranslationCache::open(sub_dir.join("cache.sqlite")) {
            let _ = sub_cache.import_json(game_id, &config.target_lang, existing_dict.clone());
        }
    }

    Ok(sub_dir.to_string_lossy().to_string())
}

pub fn remove_game_subbody(game_dir: &str) -> Result<(), String> {
    let sub_dir = PathBuf::from(game_dir).join(".tcnext");
    if sub_dir.exists() {
        fs::remove_dir_all(&sub_dir).map_err(|e| {
            format!(
                "无法删除 {}（请先关闭正在运行的游戏或子体进程，系统错误: {e}）",
                sub_dir.display()
            )
        })?;
    }
    let old_bat = PathBuf::from(game_dir).join("启动游戏_TCNext.bat");
    if old_bat.exists() {
        let _ = fs::remove_file(old_bat);
    }
    Ok(())
}

/// 一键无损还原 RPG Maker MV/MZ plugins.js 并删除桥接插件
pub fn restore_rpgmaker_plugin(game_dir: &str, engine: &EngineKind) -> Result<(), String> {
    remove_game_subbody(game_dir)?;
    let base = match engine {
        EngineKind::RpgMakerMv => PathBuf::from(game_dir).join("www").join("js"),
        EngineKind::RpgMakerMz => PathBuf::from(game_dir).join("js"),
        _ => return Err("仅支持 RPG Maker MV / MZ 还原".to_string()),
    };

    let backup_js = base.join("plugins.js.tc_bak");
    let plugins_js = base.join("plugins.js");
    if backup_js.exists() {
        fs::copy(&backup_js, &plugins_js).map_err(|e| format!("还原 plugins.js 失败: {e}"))?;
        let _ = fs::remove_file(&backup_js);
    }
    for name in [
        "TCNextBridge.js",
        "tc_next_dict.json",
    ] {
        let p = base.join("plugins").join(name);
        if p.exists() {
            let _ = fs::remove_file(&p);
        }
    }
    let fonts_dir = base.parent().unwrap_or(&base).join("fonts");
    for ext in ["ttf", "otf", "ttc", "woff2"] {
        let fp = fonts_dir.join(format!("tc_custom_font.{ext}"));
        if fp.exists() {
            let _ = fs::remove_file(&fp);
        }
    }
    Ok(())
}

/// 将用户选择的本地 .ttf / .otf / .ttc 字体文件部署到游戏 fonts 目录
pub fn deploy_custom_font_file(
    game_dir: &str,
    engine: &EngineKind,
    font_path: &str,
) -> Result<String, String> {
    let src = Path::new(font_path);
    if !src.exists() {
        return Err(format!("字体文件不存在: {font_path}"));
    }
    let ext = src
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("ttf")
        .to_lowercase();
    let fonts_dir = match engine {
        EngineKind::RpgMakerMv => PathBuf::from(game_dir).join("www").join("fonts"),
        EngineKind::RpgMakerMz => PathBuf::from(game_dir).join("fonts"),
        _ => PathBuf::from(game_dir).join(".tcnext").join("fonts"),
    };
    fs::create_dir_all(&fonts_dir).map_err(|e| format!("创建字体目录失败: {e}"))?;
    let dst = fonts_dir.join(format!("tc_custom_font.{ext}"));
    fs::copy(src, &dst).map_err(|e| format!("复制字体文件失败: {e}"))?;
    Ok(dst.to_string_lossy().to_string())
}

/// 为 Ren'Py 7 / 8 挂载轻量 .rpy Hook 脚本
pub fn mount_renpy_hook(
    game_dir: &str,
    ws_port: u16,
    auth_token: &str,
    hook_source: &str,
) -> Result<String, String> {
    let game_sub = PathBuf::from(game_dir).join("game");
    if !game_sub.exists() {
        return Err(format!("未找到 Ren'Py game 目录: {}", game_sub.display()));
    }
    let game_id = compute_game_id(Path::new(game_dir));
    let rendered = hook_source
        .replace("__TC_WS_PORT__", &ws_port.to_string())
        .replace("__TC_AUTH_TOKEN__", auth_token)
        .replace("__TC_GAME_ID__", &game_id);
    let target = game_sub.join("tc_next_hook.rpy");
    fs::write(&target, rendered).map_err(|e| format!("写入 Ren'Py Hook 失败: {e}"))?;
    Ok(target.to_string_lossy().to_string())
}

/// 一键无损移除 Ren'Py Hook 脚本及编译产物 (.rpyc)
pub fn restore_renpy_hook(game_dir: &str) -> Result<(), String> {
    remove_game_subbody(game_dir)?;
    let game_sub = PathBuf::from(game_dir).join("game");
    for name in ["tc_next_hook.rpy", "tc_next_hook.rpyc"] {
        let p = game_sub.join(name);
        if p.exists() {
            fs::remove_file(&p).map_err(|e| format!("移除 {name} 失败: {e}"))?;
        }
    }
    Ok(())
}

/// 为 Unity (Mono/IL2CPP) 自动投放预编译插件 DLL 并生成桥接配置
pub fn mount_unity_bridge(
    game_dir: &str,
    engine: &EngineKind,
    ws_port: u16,
    auth_token: &str,
    dll_bytes: &[u8],
) -> Result<String, String> {
    let root = PathBuf::from(game_dir);
    let bepinex_plugins = root.join("BepInEx").join("plugins");
    if !root.join("BepInEx").exists() {
        return Err("目标 Unity 目录未检测到 BepInEx 运行时。请先将对应架构 (x86/x64) 的 BepInEx 解压到游戏根目录，再点击挂载自动部署插件。".to_string());
    }
    fs::create_dir_all(&bepinex_plugins).map_err(|e| format!("创建 BepInEx/plugins 失败: {e}"))?;

    let dll_name = match engine {
        EngineKind::UnityIl2cpp => "TCNextUnityIl2CppPlugin.dll",
        _ => "TCNextUnityPlugin.dll",
    };
    let dll_path = bepinex_plugins.join(dll_name);
    fs::write(&dll_path, dll_bytes).map_err(|e| format!("写入 {dll_name} 失败: {e}"))?;

    let game_id = compute_game_id(Path::new(game_dir));
    let cfg_path = bepinex_plugins.join("tc_next_bridge.json");
    let cfg = serde_json::json!({
        "wsPort": ws_port,
        "authToken": auth_token,
        "gameId": game_id,
        "gameDir": game_dir
    });
    fs::write(&cfg_path, serde_json::to_string_pretty(&cfg).unwrap_or_default())
        .map_err(|e| format!("写入 Unity 桥接配置失败: {e}"))?;
    Ok(dll_path.to_string_lossy().to_string())
}

pub fn restore_unity_bridge(game_dir: &str) -> Result<(), String> {
    let root = PathBuf::from(game_dir);
    let installed_bepinex_by_tc = root.join(".tcnext").join("bepinex_installed_by_tc").exists();
    remove_game_subbody(game_dir)?;

    if installed_bepinex_by_tc {
        let bep_dir = root.join("BepInEx");
        if bep_dir.exists() {
            let _ = fs::remove_dir_all(&bep_dir);
        }
        for file_name in ["winhttp.dll", "doorstop_config.ini", ".doorstop_version", "changelog.txt"] {
            let f = root.join(file_name);
            if f.exists() {
                let _ = fs::remove_file(&f);
            }
        }
        return Ok(());
    }

    let plugins_dir = root.join("BepInEx").join("plugins");
    for name in [
        "tc_next_bridge.json",
        "TCNextUnityPlugin.dll",
        "TCNextUnityIl2CppPlugin.dll",
    ] {
        let p = plugins_dir.join(name);
        if p.exists() {
            fs::remove_file(&p).map_err(|e| format!("移除 {name} 失败: {e}"))?;
        }
    }
    for dir_name in [
        "XUnity.AutoTranslator",
        "XUnity.ResourceRedirector",
        "UnityExplorer",
        "sinai-dev-UnityExplorer",
    ] {
        let d = plugins_dir.join(dir_name);
        if d.exists() {
            let _ = fs::remove_dir_all(&d);
        }
    }
    let xuat_cfg = root.join("BepInEx").join("config").join("AutoTranslatorConfig.ini");
    if xuat_cfg.exists() {
        let _ = fs::remove_file(&xuat_cfg);
    }
    Ok(())
}
