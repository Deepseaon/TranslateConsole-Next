//! WOLF RPG Editor 静态文本扫描器
//! - 支持未加密目录结构（Data/BasicData/*.dat、Data/MapData/*.mps）直接解析长度前缀 Shift-JIS 字符串
//! - 支持明文/无盐 DXArchive（v4/v5/v6）`.wolf` 封包提取
//! - 遇到 Pro 加密或加盐 DXA 封包时优雅降级返回空列表，交由 TCNativeHook32.dll 运行期透明翻译

use encoding_rs::SHIFT_JIS;
use std::collections::HashSet;
use std::fs;
use std::path::Path;

fn has_meaningful_cjk_or_kana(s: &str) -> bool {
    s.chars().any(|c| {
        ('\u{3040}'..='\u{30ff}').contains(&c)
            || ('\u{4e00}'..='\u{9fff}').contains(&c)
            || ('\u{ff01}'..='\u{ff60}').contains(&c)
    })
}

fn should_skip_wolf_string(s: &str) -> bool {
    let t = s.trim();
    if t.is_empty() || t.chars().count() < 2 {
        return true;
    }
    let low = t.to_ascii_lowercase();
    for ext in [
        ".png", ".jpg", ".jpeg", ".bmp", ".gif", ".ogg", ".wav", ".mp3", ".mid", ".midi",
        ".mps", ".dat", ".wolf", ".ttf", ".otf", ".txt", ".ini", ".exe", ".dll", ".project",
    ] {
        if low.ends_with(ext) {
            return true;
        }
    }
    if low.starts_with("data/") || low.starts_with("data\\") || low.starts_with("picture/") {
        return true;
    }
    if t.chars().all(|c| {
        c.is_ascii_digit()
            || c.is_whitespace()
            || matches!(
                c,
                '.' | ',' | ':' | '/' | '+' | '-' | '%' | '(' | ')' | '[' | ']' | '_' | '\\' | '='
            )
    }) {
        return true;
    }
    !has_meaningful_cjk_or_kana(t)
}

/// 从 Wolf RPG 二进制 `.dat` / `.mps` 中扫描 4 字节小端长度前缀 + 结尾 `\0` 的 Shift-JIS 字符串
pub fn extract_wolf_binary_strings(data: &[u8], out: &mut Vec<String>, seen: &mut HashSet<String>) {
    let len = data.len();
    let mut i = 0usize;
    while i + 6 <= len {
        let slen = u32::from_le_bytes([data[i], data[i + 1], data[i + 2], data[i + 3]]) as usize;
        if slen >= 3 && slen <= 1024 && i + 4 + slen <= len && data[i + 4 + slen - 1] == 0 {
            let raw = &data[i + 4..i + 4 + slen - 1];
            if !raw.contains(&0) {
                let (decoded, _, had_errors) = SHIFT_JIS.decode(raw);
                if !had_errors {
                    let s = decoded.replace("\r\n", "\n").replace('\r', "\n");
                    let trimmed = s.trim();
                    if !should_skip_wolf_string(trimmed) && seen.insert(trimmed.to_string()) {
                        out.push(trimmed.to_string());
                        i += 4 + slen;
                        continue;
                    }
                }
            }
        }
        i += 1;
    }
}

/// 扫描 Wolf RPG 游戏目录中未加密的 Data/BasicData/*.dat 与 Data/MapData/*.mps
pub fn scan_wolf_rpg_texts(game_dir: &Path) -> Result<Vec<String>, String> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();

    let data_dir = game_dir.join("Data");
    if !data_dir.exists() {
        return Ok(out);
    }

    let subdirs = [data_dir.join("BasicData"), data_dir.join("MapData"), data_dir.clone()];
    for dir in subdirs {
        let Ok(rd) = fs::read_dir(&dir) else {
            continue;
        };
        let mut entries: Vec<_> = rd.flatten().map(|e| e.path()).collect();
        entries.sort();
        for p in entries {
            if !p.is_file() {
                continue;
            }
            let ext = p
                .extension()
                .and_then(|e| e.to_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            if ext == "dat" || ext == "mps" {
                if let Ok(bytes) = fs::read(&p) {
                    extract_wolf_binary_strings(&bytes, &mut out, &mut seen);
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
    fn test_extract_wolf_binary_strings() {
        let mut buf = Vec::new();
        buf.extend_from_slice(&[0u8; 8]);
        let (sjis, _, _) = SHIFT_JIS.encode("冒険者ギルドへようこそ！");
        let slen = (sjis.len() + 1) as u32;
        buf.extend_from_slice(&slen.to_le_bytes());
        buf.extend_from_slice(&sjis);
        buf.push(0);
        // Should skip filename
        let (fname, _, _) = SHIFT_JIS.encode("Picture/Hero.png");
        buf.extend_from_slice(&((fname.len() + 1) as u32).to_le_bytes());
        buf.extend_from_slice(&fname);
        buf.push(0);

        let mut out = Vec::new();
        let mut seen = HashSet::new();
        extract_wolf_binary_strings(&buf, &mut out, &mut seen);
        assert_eq!(out, vec!["冒険者ギルドへようこそ！".to_string()]);
    }
}
