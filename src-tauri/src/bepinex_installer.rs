use crate::models::EngineKind;
use reqwest::Client;
use std::fs;
use std::io::Cursor;
use std::path::{Path, PathBuf};
use zip::ZipArchive;

/// 返回对应架构与后端的官方 BepInEx 压缩包文件名及下载地址
fn bepinex_package_info(engine: &EngineKind, arch: &str) -> Result<(&'static str, &'static str), String> {
    let is_x86 = arch == "x86";
    match engine {
        EngineKind::UnityMono => {
            if is_x86 {
                Ok((
                    "BepInEx_win_x86_5.4.23.2.zip",
                    "https://github.com/BepInEx/BepInEx/releases/download/v5.4.23.2/BepInEx_win_x86_5.4.23.2.zip",
                ))
            } else {
                Ok((
                    "BepInEx_win_x64_5.4.23.2.zip",
                    "https://github.com/BepInEx/BepInEx/releases/download/v5.4.23.2/BepInEx_win_x64_5.4.23.2.zip",
                ))
            }
        }
        EngineKind::UnityIl2cpp => {
            if is_x86 {
                Ok((
                    "BepInEx-Unity.IL2CPP-win-x86-6.0.0-be.697.zip",
                    "https://builds.bepinex.dev/projects/bepinex_be/697/BepInEx-Unity.IL2CPP-win-x86-6.0.0-be.697%2B5362580.zip",
                ))
            } else {
                Ok((
                    "BepInEx-Unity.IL2CPP-win-x64-6.0.0-be.697.zip",
                    "https://builds.bepinex.dev/projects/bepinex_be/697/BepInEx-Unity.IL2CPP-win-x64-6.0.0-be.697%2B5362580.zip",
                ))
            }
        }
        _ => Err("仅 Unity Mono / IL2CPP 引擎需要部署 BepInEx".to_string()),
    }
}

async fn download_and_extract_zip(
    http: &Client,
    cache_dir: &Path,
    target_dir: &Path,
    file_name: &str,
    url: &str,
    label: &str,
) -> Result<(), String> {
    let bep_cache = cache_dir.join("bepinex_cache");
    fs::create_dir_all(&bep_cache).map_err(|e| format!("创建 {label} 缓存目录失败: {e}"))?;
    let cached_zip = bep_cache.join(file_name);

    let zip_bytes = if cached_zip.exists() {
        fs::read(&cached_zip).map_err(|e| format!("读取本地 {label} 缓存失败: {e}"))?
    } else {
        let resp = http
            .get(url)
            .send()
            .await
            .map_err(|e| format!("下载 {label} 失败 ({url}): {e}"))?;
        if !resp.status().is_success() {
            return Err(format!("下载 {label} 返回 HTTP {}", resp.status()));
        }
        let bytes = resp
            .bytes()
            .await
            .map_err(|e| format!("读取 {label} 下载流失败: {e}"))?
            .to_vec();
        let _ = fs::write(&cached_zip, &bytes);
        bytes
    };

    let reader = Cursor::new(zip_bytes);
    let mut archive = ZipArchive::new(reader).map_err(|e| format!("解析 {label} ZIP 失败: {e}"))?;

    for i in 0..archive.len() {
        let mut entry = archive.by_index(i).map_err(|e| e.to_string())?;
        let Some(rel_path) = entry.enclosed_name().map(|p| p.to_path_buf()) else {
            continue;
        };
        let out_path = target_dir.join(rel_path);
        if entry.is_dir() {
            fs::create_dir_all(&out_path).map_err(|e| e.to_string())?;
        } else {
            if let Some(parent) = out_path.parent() {
                fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            }
            let mut out_file = fs::File::create(&out_path).map_err(|e| e.to_string())?;
            std::io::copy(&mut entry, &mut out_file).map_err(|e| e.to_string())?;
        }
    }

    Ok(())
}

/// 若游戏根目录尚未安装 BepInEx，自动下载（带本地缓存）并解压到游戏根目录
pub async fn ensure_bepinex_installed(
    http: &Client,
    cache_dir: &Path,
    game_dir: &str,
    engine: &EngineKind,
    arch: &str,
) -> Result<bool, String> {
    let root = PathBuf::from(game_dir);
    if root.join("BepInEx").exists() && root.join("winhttp.dll").exists() {
        return Ok(false); // 已安装，无需重复部署
    }

    let (file_name, url) = bepinex_package_info(engine, arch)?;
    download_and_extract_zip(http, cache_dir, &root, file_name, url, "BepInEx").await?;
    Ok(true)
}

/// 部署 XUnity.AutoTranslator 到 BepInEx，并写入指向 TC-Next 本地 HTTP 端点的配置
pub async fn ensure_xuat_installed(
    http: &Client,
    cache_dir: &Path,
    game_dir: &str,
    engine: &EngineKind,
    http_port: u16,
    source_lang: &str,
    target_lang: &str,
    game_id: &str,
) -> Result<(), String> {
    let root = PathBuf::from(game_dir);
    let (file_name, url) = match engine {
        EngineKind::UnityMono => (
            "XUnity.AutoTranslator-BepInEx-5.6.3.1.zip",
            "https://github.com/bbepis/XUnity.AutoTranslator/releases/download/v5.6.3.1/XUnity.AutoTranslator-BepInEx-5.6.3.1.zip",
        ),
        EngineKind::UnityIl2cpp => (
            "XUnity.AutoTranslator-BepInEx-IL2CPP-5.6.3.1.zip",
            "https://github.com/bbepis/XUnity.AutoTranslator/releases/download/v5.6.3.1/XUnity.AutoTranslator-BepInEx-IL2CPP-5.6.3.1.zip",
        ),
        _ => return Err("仅 Unity Mono / IL2CPP 支持部署 XUnity.AutoTranslator".to_string()),
    };

    let xuat_dir = root.join("BepInEx").join("plugins").join("XUnity.AutoTranslator");
    if !xuat_dir.exists() {
        download_and_extract_zip(
            http,
            cache_dir,
            &root,
            file_name,
            url,
            "XUnity.AutoTranslator",
        )
        .await?;
    }

    let config_dir = root.join("BepInEx").join("config");
    fs::create_dir_all(&config_dir).map_err(|e| format!("创建 BepInEx/config 失败: {e}"))?;
    let ini_path = config_dir.join("AutoTranslatorConfig.ini");
    let ini_content = format!(
        "[Service]\r\nEndpoint=CustomTranslate\r\nFallbackEndpoint=\r\n\r\n[General]\r\nLanguage={target_lang}\r\nFromLanguage={source_lang}\r\n\r\n[Files]\r\nDirectory=Translation\\{{Lang}}\\Text\r\nOutputFile=Translation\\{{Lang}}\\Text\\_AutoGeneratedTranslations.txt\r\n\r\n[TextFrameworks]\r\nEnableUGUI=True\r\nEnableNGUI=True\r\nEnableTextMeshPro=True\r\nEnableTextMesh=True\r\nEnableIMGUI=True\r\nEnableUIElements=True\r\nEnableFairyGUI=True\r\n\r\n[Behaviour]\r\nMaxCharactersPerTranslation=500\r\nEnableBatching=False\r\nEnableUIResizing=True\r\nIgnoreWhitespaceInDialogue=False\r\nBlacklistedIMGUIPlugins=UnityExplorer\r\nEnableSilentMode=False\r\n\r\n[Custom]\r\nUrl=http://127.0.0.1:{http_port}/xuat/{game_id}\r\nEnableShortDelay=True\r\nDisableSpamChecks=True\r\n"
    );
    fs::write(&ini_path, ini_content).map_err(|e| format!("写入 AutoTranslatorConfig.ini 失败: {e}"))?;

    // 自动清理旧版可能污染的 "原文=原文" 坏条目，让 XUnity 重新拉取真实译文
    let auto_tr_path = root
        .join("BepInEx")
        .join("Translation")
        .join(target_lang)
        .join("Text")
        .join("_AutoGeneratedTranslations.txt");
    if auto_tr_path.exists() {
        if let Ok(raw) = fs::read_to_string(&auto_tr_path) {
            let mut cleaned = Vec::new();
            let mut removed = 0usize;
            for line in raw.lines() {
                let clean_line = line.trim_start_matches('\u{feff}');
                if let Some((k, v)) = split_xuat_kv(clean_line) {
                    let k_flat = k.replace("\\r\\n", "").replace("\\n", "");
                    let v_flat = v.replace("\\r\\n", "").replace("\\n", "");
                    let same_text = k == v || k_flat == v_flat;
                    let is_junk = k.contains("BepInEx\\\\") || k.contains("UnityExplorer") || k.starts_with("AudioObject:");
                    if (same_text && (crate::translator::count_japanese_kana(k) > 0 || k.chars().any(|c| ('\u{4E00}'..='\u{9FFF}').contains(&c)))) || is_junk {
                        removed += 1;
                        continue;
                    }
                }
                cleaned.push(clean_line);
            }
            if removed > 0 {
                let _ = fs::write(&auto_tr_path, cleaned.join("\r\n"));
            }
        }
    }

    Ok(())
}

fn split_xuat_kv(line: &str) -> Option<(&str, &str)> {
    let bytes = line.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\\' {
            i += 2;
            continue;
        }
        if bytes[i] == b'=' {
            return Some((&line[..i], &line[i + 1..]));
        }
        i += 1;
    }
    None
}

/// 可选部署 UnityExplorer 作弊与运行时调试器到 BepInEx/plugins
pub async fn ensure_unity_explorer_installed(
    http: &Client,
    cache_dir: &Path,
    game_dir: &str,
    engine: &EngineKind,
) -> Result<(), String> {
    let root = PathBuf::from(game_dir);
    let plugins_dir = root.join("BepInEx").join("plugins");
    fs::create_dir_all(&plugins_dir).map_err(|e| format!("创建 BepInEx/plugins 失败: {e}"))?;

    let (file_name, url) = match engine {
        EngineKind::UnityMono => (
            "UnityExplorer.BepInEx5.Mono.zip",
            "https://github.com/yukieiji/UnityExplorer/releases/download/v4.13.6/UnityExplorer.BepInEx5.Mono.zip",
        ),
        EngineKind::UnityIl2cpp => (
            "UnityExplorer.BepInEx.Unity.IL2CPP.CoreCLR.zip",
            "https://github.com/yukieiji/UnityExplorer/releases/download/v4.13.6/UnityExplorer.BepInEx.Unity.IL2CPP.CoreCLR.zip",
        ),
        _ => return Err("仅 Unity Mono / IL2CPP 支持部署 UnityExplorer".to_string()),
    };

    // 官方 UnityExplorer ZIP 内部自带 plugins/sinai-dev-UnityExplorer/... 结构，直接解压到 BepInEx/ 下避免套娃与重复加载
    let bep_dir = root.join("BepInEx");
    let legacy_dup = plugins_dir.join("UnityExplorer");
    if legacy_dup.exists() {
        let _ = fs::remove_dir_all(&legacy_dup);
    }
    let ue_dir = plugins_dir.join("sinai-dev-UnityExplorer");
    if !ue_dir.exists() {
        download_and_extract_zip(http, cache_dir, &bep_dir, file_name, url, "UnityExplorer").await?;
    }

    Ok(())
}
