use crate::models::EngineKind;
use crate::rgss_scanner::{extract_rgss_game_texts, OrderedTexts};
use chrono::Local;
use regex::Regex;
use serde_json::Value;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use zip::ZipArchive;

/// 统一静态扫描入口：支持 MV/MZ 明文、NW.js 单文件 ZIP、RGSS (XP/VX/VX Ace 含 Game.rgss3a)、Ren'Py (.rpy)
pub fn extract_game_static_texts(
    game_dir: &str,
    exe_path: Option<&str>,
    engine: Option<&EngineKind>,
) -> Result<Vec<String>, String> {
    match engine {
        Some(EngineKind::RpgMakerXp | EngineKind::RpgMakerVx | EngineKind::RpgMakerVxAce) => {
            return extract_rgss_game_texts(game_dir);
        }
        Some(EngineKind::RenpyPy2 | EngineKind::RenpyPy3) => {
            return extract_renpy_static_texts(game_dir);
        }
        Some(EngineKind::WolfRpg) => {
            let texts = crate::wolf_scanner::scan_wolf_rpg_texts(Path::new(game_dir))?;
            if !texts.is_empty() {
                return Ok(texts);
            }
            return Err("该 WOLF RPG 游戏使用加密 .wolf 封包，无法离线解包扫描；请直接点击「一键启动并接入」，游戏运行时将通过原生 Hook 自动实时翻译并沉淀词库。".to_string());
        }
        Some(EngineKind::RpgMakerPacked) => {
            if let Ok(texts) = extract_nwjs_zip_texts(game_dir, exe_path) {
                if !texts.is_empty() {
                    return Ok(texts);
                }
            }
            return Err("PACKED_NEEDS_RUNTIME: 该单文件游戏使用加密封包（如 Enigma Virtual Box），无法离线读取磁盘文件。请先点击“一键启动并接入”启动游戏，再点“全量扫描”即可直接从运行中的游戏内存透明提取全部文本！".to_string());
        }
        _ => {}
    }

    // 自动回退探测顺序：MV/MZ 明文 -> RGSS -> Ren'Py -> NW.js ZIP
    if let Ok(texts) = extract_rpgmaker_data_texts(game_dir) {
        return Ok(texts);
    }
    if let Ok(texts) = extract_rgss_game_texts(game_dir) {
        return Ok(texts);
    }
    if let Ok(texts) = extract_renpy_static_texts(game_dir) {
        return Ok(texts);
    }
    if let Ok(texts) = extract_nwjs_zip_texts(game_dir, exe_path) {
        if !texts.is_empty() {
            return Ok(texts);
        }
    }

    Err("未在游戏目录找到可静态扫描的明文数据（若为 Enigma 单文件封包游戏，请先启动游戏连上桥接后再执行运行时全量扫描）".to_string())
}

/// 按逻辑顺序收集 RPG Maker MV/MZ data/*.json 中的可翻译文本（保序去重 + 合并多行对话段 + 过滤内部代号）
pub fn extract_rpgmaker_data_texts(game_dir: &str) -> Result<Vec<String>, String> {
    let base = PathBuf::from(game_dir);
    let data_dir = if base.join("data").exists() {
        base.join("data")
    } else if base.join("www").join("data").exists() {
        base.join("www").join("data")
    } else {
        return Err("未找到 RPG Maker data 目录（可能为封包游戏）".to_string());
    };

    let mut json_files: Vec<(String, PathBuf)> = Vec::new();
    let entries = fs::read_dir(&data_dir).map_err(|e| format!("读取 data 目录失败: {e}"))?;
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|s| s.to_str()) != Some("json") {
            continue;
        }
        if let Some(fname) = path.file_name().and_then(|s| s.to_str()) {
            json_files.push((fname.to_string(), path));
        }
    }

    json_files.sort_by(|a, b| json_file_sort_key(&a.0).cmp(&json_file_sort_key(&b.0)));

    let mut out = OrderedTexts::default();
    for (fname, path) in json_files {
        let Ok(raw) = fs::read_to_string(&path) else {
            continue;
        };
        let Ok(val) = serde_json::from_str::<Value>(raw.trim_start_matches('\u{feff}')) else {
            continue;
        };
        extract_mv_mz_file(&fname, &val, &mut out);
    }

    Ok(out.into_vec())
}

/// 尝试直接从 NW.js 拼接 ZIP 单文件 .exe 或 package.nw 中提取 data/*.json
pub fn extract_nwjs_zip_texts(game_dir: &str, exe_path: Option<&str>) -> Result<Vec<String>, String> {
    let mut candidates = Vec::new();
    if let Some(ep) = exe_path {
        candidates.push(PathBuf::from(ep));
    }
    let root = Path::new(game_dir);
    for extra in ["package.nw", "Game.exe", "nw.exe"] {
        let p = root.join(extra);
        if p.exists() && !candidates.contains(&p) {
            candidates.push(p);
        }
    }

    for cand in candidates {
        let Ok(file) = fs::File::open(&cand) else {
            continue;
        };
        let Ok(mut archive) = ZipArchive::new(file) else {
            continue;
        };

        let mut json_entries: Vec<(String, usize)> = Vec::new();
        for i in 0..archive.len() {
            if let Ok(ent) = archive.by_index(i) {
                let name = ent.name().replace('\\', "/");
                let lower = name.to_ascii_lowercase();
                if lower.ends_with(".json")
                    && (lower.starts_with("data/") || lower.starts_with("www/data/"))
                {
                    let base = name.rsplit('/').next().unwrap_or(&name).to_string();
                    json_entries.push((base, i));
                }
            }
        }
        if json_entries.is_empty() {
            continue;
        }
        json_entries.sort_by(|a, b| json_file_sort_key(&a.0).cmp(&json_file_sort_key(&b.0)));

        let mut out = OrderedTexts::default();
        for (fname, idx) in json_entries {
            if let Ok(mut ent) = archive.by_index(idx) {
                let mut raw = String::new();
                if ent.read_to_string(&mut raw).is_ok() {
                    if let Ok(val) = serde_json::from_str::<Value>(raw.trim_start_matches('\u{feff}')) {
                        extract_mv_mz_file(&fname, &val, &mut out);
                    }
                }
            }
        }
        let vec = out.into_vec();
        if !vec.is_empty() {
            return Ok(vec);
        }
    }

    Err("未在封包内发现标准 ZIP 格式的 data/*.json".to_string())
}

fn json_file_sort_key(fname: &str) -> (u8, u32, String) {
    let lower = fname.to_ascii_lowercase();
    if lower == "system.json" {
        (0, 0, lower)
    } else if lower == "commonevents.json" {
        (2, 0, lower)
    } else if lower.starts_with("map") && lower != "mapinfos.json" {
        let num = lower
            .trim_start_matches("map")
            .trim_end_matches(".json")
            .parse::<u32>()
            .unwrap_or(9999);
        (3, num, lower)
    } else {
        (1, 0, lower)
    }
}

pub fn extract_mv_mz_file(fname: &str, val: &Value, out: &mut OrderedTexts) {
    let lower = fname.to_ascii_lowercase();
    if lower == "mapinfos.json" || lower == "tilesets.json" || lower == "animations.json" {
        return;
    }

    if lower == "system.json" {
        if let Some(obj) = val.as_object() {
            for k in ["gameTitle", "currencyUnit"] {
                if let Some(s) = obj.get(k).and_then(|v| v.as_str()) {
                    out.push(s);
                }
            }
            for arr_key in ["elements", "equipTypes", "skillTypes", "weaponTypes", "armorTypes"] {
                if let Some(arr) = obj.get(arr_key).and_then(|v| v.as_array()) {
                    for item in arr {
                        if let Some(s) = item.as_str() {
                            out.push(s);
                        }
                    }
                }
            }
            if let Some(terms) = obj.get("terms").and_then(|v| v.as_object()) {
                for tk in ["basic", "commands", "params"] {
                    if let Some(arr) = terms.get(tk).and_then(|v| v.as_array()) {
                        for item in arr {
                            if let Some(s) = item.as_str() {
                                out.push(s);
                            }
                        }
                    }
                }
                if let Some(msgs) = terms.get("messages").and_then(|v| v.as_object()) {
                    for (_, mv) in msgs {
                        if let Some(s) = mv.as_str() {
                            out.push(s);
                        }
                    }
                }
            }
        }
        return;
    }

    if lower.starts_with("map") {
        if let Some(obj) = val.as_object() {
            if let Some(dn) = obj.get("displayName").and_then(|v| v.as_str()) {
                out.push(dn);
            }
            if let Some(events) = obj.get("events").and_then(|v| v.as_array()) {
                for ev in events {
                    if let Some(pages) = ev.get("pages").and_then(|v| v.as_array()) {
                        for page in pages {
                            if let Some(list) = page.get("list").and_then(|v| v.as_array()) {
                                extract_mv_event_list(list, out);
                            }
                        }
                    }
                }
            }
        }
        return;
    }

    if lower == "commonevents.json" {
        if let Some(arr) = val.as_array() {
            for ce in arr {
                if let Some(list) = ce.get("list").and_then(|v| v.as_array()) {
                    extract_mv_event_list(list, out);
                }
            }
        }
        return;
    }

    if lower == "troops.json" {
        if let Some(arr) = val.as_array() {
            for tr in arr {
                if let Some(pages) = tr.get("pages").and_then(|v| v.as_array()) {
                    for page in pages {
                        if let Some(list) = page.get("list").and_then(|v| v.as_array()) {
                            extract_mv_event_list(list, out);
                        }
                    }
                }
            }
        }
        return;
    }

    // 标准数据库文件：Actors / Classes / Skills / Items / Weapons / Armors / Enemies / States
    if let Some(arr) = val.as_array() {
        for item in arr {
            let Some(obj) = item.as_object() else {
                continue;
            };
            for field in [
                "name",
                "nickname",
                "description",
                "profile",
                "message1",
                "message2",
                "message3",
                "message4",
            ] {
                if let Some(s) = obj.get(field).and_then(|v| v.as_str()) {
                    out.push(s);
                }
            }
        }
    }
}

fn extract_mv_event_list(list: &[Value], out: &mut OrderedTexts) {
    let mut idx = 0;
    while idx < list.len() {
        let code = list[idx].get("code").and_then(|v| v.as_i64()).unwrap_or(0);
        if code == 401 || code == 405 {
            let mut block = Vec::new();
            while idx < list.len()
                && list[idx].get("code").and_then(|v| v.as_i64()).unwrap_or(0) == code
            {
                if let Some(s) = list[idx]
                    .get("parameters")
                    .and_then(|p| p.as_array())
                    .and_then(|a| a.first())
                    .and_then(|v| v.as_str())
                {
                    block.push(s.to_string());
                    out.push(s);
                }
                idx += 1;
            }
            if block.len() > 1 {
                out.push(&block.join("\n"));
            }
            continue;
        } else if code == 101 {
            // RPG Maker MZ 说话人名位于 parameters[4]
            if let Some(speaker) = list[idx]
                .get("parameters")
                .and_then(|p| p.as_array())
                .and_then(|a| a.get(4))
                .and_then(|v| v.as_str())
            {
                out.push(speaker);
            }
        } else if code == 102 {
            if let Some(choices) = list[idx]
                .get("parameters")
                .and_then(|p| p.as_array())
                .and_then(|a| a.first())
                .and_then(|v| v.as_array())
            {
                for ch in choices {
                    if let Some(s) = ch.as_str() {
                        out.push(s);
                    }
                }
            }
        }
        idx += 1;
    }
}

/// 扫描 Ren'Py game/**/*.rpy 明文脚本对话与菜单文本
fn extract_renpy_static_texts(game_dir: &str) -> Result<Vec<String>, String> {
    let game_sub = Path::new(game_dir).join("game");
    if !game_sub.is_dir() {
        return Err("未找到 Ren'Py game 目录".to_string());
    }
    let mut rpy_files = Vec::new();
    collect_rpy_files(&game_sub, &mut rpy_files);
    rpy_files.sort();

    let dlg_re = Regex::new(r#"^\s*(?:[A-Za-z_][A-Za-z0-9_]*\s+)?"((?:[^"\\]|\\.)+)"(?:\s*:)?"#)
        .expect("valid renpy regex");
    let mut out = OrderedTexts::default();

    for path in rpy_files {
        let Ok(content) = fs::read_to_string(&path) else {
            continue;
        };
        for line in content.lines() {
            let trimmed = line.trim();
            if trimmed.is_empty()
                || trimmed.starts_with('#')
                || trimmed.starts_with("define ")
                || trimmed.starts_with("default ")
                || trimmed.starts_with("image ")
                || trimmed.starts_with("play ")
                || trimmed.starts_with("scene ")
                || trimmed.starts_with("show ")
                || trimmed.starts_with("jump ")
                || trimmed.starts_with("call ")
            {
                continue;
            }
            if let Some(caps) = dlg_re.captures(line) {
                let raw = caps[1]
                    .replace("\\n", "\n")
                    .replace("\\\"", "\"")
                    .replace("\\\\", "\\");
                out.push(&raw);
            }
        }
    }

    let items = out.into_vec();
    if items.is_empty() {
        return Err("未在 Ren'Py game 目录发现明文 .rpy 对话（可能已打包为 .rpa，启动游戏后实时翻译即可）".to_string());
    }
    Ok(items)
}

fn collect_rpy_files(dir: &Path, acc: &mut Vec<PathBuf>) {
    let Ok(rd) = fs::read_dir(dir) else {
        return;
    };
    for ent in rd.flatten() {
        let p = ent.path();
        if p.is_dir() {
            collect_rpy_files(&p, acc);
        } else if p.extension().and_then(|e| e.to_str()) == Some("rpy") {
            if p.file_name().and_then(|n| n.to_str()) != Some("tc_next_hook.rpy") {
                acc.push(p);
            }
        }
    }
}

/// 一键备份游戏存档目录到 <game_dir>/TCNext_SaveBackups/<timestamp>/
pub fn backup_save_directory(save_dir: &str) -> Result<String, String> {
    let src = PathBuf::from(save_dir);
    if !src.exists() {
        return Err(format!("存档目录不存在: {save_dir}"));
    }
    let parent = src.parent().unwrap_or_else(|| Path::new("."));
    let stamp = Local::now().format("%Y%m%d_%H%M%S").to_string();
    let dst = parent.join("TCNext_SaveBackups").join(&stamp);
    copy_dir_recursive(&src, &dst)?;
    Ok(dst.to_string_lossy().to_string())
}

fn copy_dir_recursive(src: &Path, dst: &Path) -> Result<(), String> {
    fs::create_dir_all(dst).map_err(|e| format!("创建备份目录失败: {e}"))?;
    let entries = fs::read_dir(src).map_err(|e| format!("读取存档目录失败: {e}"))?;
    for entry in entries.flatten() {
        let p = entry.path();
        let target = dst.join(entry.file_name());
        if p.is_dir() {
            copy_dir_recursive(&p, &target)?;
        } else {
            fs::copy(&p, &target).map_err(|e| format!("复制存档文件失败: {e}"))?;
        }
    }
    Ok(())
}
