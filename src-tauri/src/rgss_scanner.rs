use std::collections::HashSet;
use std::fs;
use std::path::Path;

/// 保序去重文本集合
#[derive(Default)]
pub struct OrderedTexts {
    seen: HashSet<String>,
    items: Vec<String>,
}

impl OrderedTexts {
    pub fn push(&mut self, raw: &str) {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return;
        }
        // 过滤纯数字/纯标点/纯空白
        if trimmed
            .chars()
            .all(|c| c.is_ascii_digit() || c.is_ascii_punctuation() || c.is_whitespace())
        {
            return;
        }
        // 过滤常见引擎内部代号（如 EV001, MAP001, BGM_01 等纯 ASCII 下划线代号）
        if is_internal_code(trimmed) {
            return;
        }
        if self.seen.insert(raw.to_string()) {
            self.items.push(raw.to_string());
        }
    }

    pub fn into_vec(self) -> Vec<String> {
        self.items
    }
}

pub fn is_internal_code(s: &str) -> bool {
    if s.len() <= 24
        && (s.starts_with("EV0") || s.starts_with("EV1") || s.starts_with("MAP0"))
        && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
    {
        return true;
    }
    false
}

/// 扫描 RPG Maker XP / VX / VX Ace 目录（支持加密封包 Game.rgss3a / Game.rgss2a / Game.rgssad 与明文 Data/*.rvdata2）
pub fn extract_rgss_game_texts(game_dir: &str) -> Result<Vec<String>, String> {
    let root = Path::new(game_dir);
    let mut entries: Vec<(String, Vec<u8>)> = Vec::new();

    // 1. 优先扫描明文 Data 目录
    for dir_name in ["Data", "data"] {
        let data_dir = root.join(dir_name);
        if data_dir.is_dir() {
            if let Ok(rd) = fs::read_dir(&data_dir) {
                for ent in rd.flatten() {
                    let p = ent.path();
                    if let Some(ext) = p.extension().and_then(|e| e.to_str()) {
                        let ext_l = ext.to_ascii_lowercase();
                        if matches!(ext_l.as_str(), "rvdata2" | "rvdata" | "rxdata") {
                            if let Some(fname) = p.file_name().and_then(|n| n.to_str()) {
                                if should_scan_rgss_file(fname) {
                                    if let Ok(bytes) = fs::read(&p) {
                                        entries.push((fname.to_string(), bytes));
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    // 2. 若明文 Data 缺失或为空，直接内存中解包 Game.rgss3a / Game.rgss2a / Game.rgssad
    if entries.is_empty() {
        let mut archive_path = None;
        for candidate in ["Game.rgss3a", "Game.rgss2a", "Game.rgssad"] {
            let p = root.join(candidate);
            if p.exists() {
                archive_path = Some(p);
                break;
            }
        }
        if archive_path.is_none() {
            if let Ok(rd) = fs::read_dir(root) {
                for ent in rd.flatten() {
                    let p = ent.path();
                    if let Some(ext) = p.extension().and_then(|e| e.to_str()) {
                        if matches!(ext.to_ascii_lowercase().as_str(), "rgss3a" | "rgss2a" | "rgssad") {
                            archive_path = Some(p);
                            break;
                        }
                    }
                }
            }
        }
        if let Some(ap) = archive_path {
            let raw = fs::read(&ap).map_err(|e| format!("读取 RGSS 归档失败: {e}"))?;
            entries = unpack_rgss_archive(&raw)?;
        }
    }

    if entries.is_empty() {
        return Err("未找到 RGSS Data 目录或 Game.rgss3a/rgss2a/rgssad 归档文件".to_string());
    }

    // 排序：System -> 数据库 -> CommonEvents -> Map001..MapNNN
    entries.sort_by(|a, b| file_sort_rank(&a.0).cmp(&file_sort_rank(&b.0)).then_with(|| a.0.cmp(&b.0)));

    let mut out = OrderedTexts::default();
    for (name, bytes) in entries {
        if let Ok(val) = parse_ruby_marshal(&bytes) {
            extract_from_marshal(&name, &val, &mut out);
        }
    }

    Ok(out.into_vec())
}

fn should_scan_rgss_file(name: &str) -> bool {
    let base = name.rsplit(['/', '\\']).next().unwrap_or(name);
    let lower = base.to_ascii_lowercase();
    if !(lower.ends_with(".rvdata2") || lower.ends_with(".rvdata") || lower.ends_with(".rxdata")) {
        return false;
    }
    if lower.starts_with("scripts.")
        || lower.starts_with("tilesets.")
        || lower.starts_with("animations.")
        || lower.starts_with("mapinfos.")
    {
        return false;
    }
    true
}

fn file_sort_rank(name: &str) -> u8 {
    let base = name.rsplit(['/', '\\']).next().unwrap_or(name).to_ascii_lowercase();
    if base.starts_with("system.") {
        0
    } else if base.starts_with("commonevents.") {
        2
    } else if base.starts_with("map") {
        3
    } else {
        1
    }
}

/// 纯内存解包 RGSSAD v1 (XP/VX) 与 RGSSAD v3 (VX Ace)
pub fn unpack_rgss_archive(data: &[u8]) -> Result<Vec<(String, Vec<u8>)>, String> {
    if data.len() < 12 || &data[0..7] != b"RGSSAD\0" {
        return Err("不是有效的 RGSSAD 归档文件".to_string());
    }
    let version = data[7];
    match version {
        3 => unpack_rgssad_v3(data),
        1 | 2 => unpack_rgssad_v1(data),
        _ => Err(format!("不支持的 RGSSAD 版本号: {version}")),
    }
}

fn read_u32_le(data: &[u8], pos: &mut usize) -> Option<u32> {
    if *pos + 4 > data.len() {
        return None;
    }
    let v = u32::from_le_bytes([data[*pos], data[*pos + 1], data[*pos + 2], data[*pos + 3]]);
    *pos += 4;
    Some(v)
}

fn decrypt_rgss_payload(src: &[u8], mut key: u32) -> Vec<u8> {
    let mut out = src.to_vec();
    let mut i = 0;
    while i < out.len() {
        let kb = key.to_le_bytes();
        for j in 0..4 {
            if i + j < out.len() {
                out[i + j] ^= kb[j];
            }
        }
        key = key.wrapping_mul(7).wrapping_add(3);
        i += 4;
    }
    out
}

fn unpack_rgssad_v3(data: &[u8]) -> Result<Vec<(String, Vec<u8>)>, String> {
    let mut pos = 8usize;
    let base_key = read_u32_le(data, &mut pos).ok_or("RGSSAD v3 头部不完整")?;
    let master_key = base_key.wrapping_mul(9).wrapping_add(3);
    let mk_bytes = master_key.to_le_bytes();

    let mut files = Vec::new();
    loop {
        let Some(raw_offset) = read_u32_le(data, &mut pos) else {
            break;
        };
        let offset = (raw_offset ^ master_key) as usize;
        if offset == 0 {
            break;
        }
        let Some(raw_size) = read_u32_le(data, &mut pos) else {
            break;
        };
        let Some(raw_fkey) = read_u32_le(data, &mut pos) else {
            break;
        };
        let Some(raw_nlen) = read_u32_le(data, &mut pos) else {
            break;
        };
        let size = (raw_size ^ master_key) as usize;
        let file_key = raw_fkey ^ master_key;
        let name_len = (raw_nlen ^ master_key) as usize;
        if pos + name_len > data.len() {
            break;
        }
        let mut name_bytes = Vec::with_capacity(name_len);
        for i in 0..name_len {
            name_bytes.push(data[pos + i] ^ mk_bytes[i % 4]);
        }
        pos += name_len;
        let name = String::from_utf8_lossy(&name_bytes).to_string();

        if should_scan_rgss_file(&name) && offset.saturating_add(size) <= data.len() {
            let dec = decrypt_rgss_payload(&data[offset..offset + size], file_key);
            files.push((name, dec));
        }
    }
    Ok(files)
}

fn unpack_rgssad_v1(data: &[u8]) -> Result<Vec<(String, Vec<u8>)>, String> {
    let mut pos = 8usize;
    let mut key: u32 = 0xDEAD_CAFE;
    let mut files = Vec::new();

    while pos + 4 <= data.len() {
        let Some(raw_nlen) = read_u32_le(data, &mut pos) else {
            break;
        };
        let name_len = (raw_nlen ^ key) as usize;
        key = key.wrapping_mul(7).wrapping_add(3);
        if name_len == 0 || name_len > 512 || pos + name_len > data.len() {
            break;
        }
        let mut name_bytes = Vec::with_capacity(name_len);
        for i in 0..name_len {
            name_bytes.push(data[pos + i] ^ (key as u8));
            key = key.wrapping_mul(7).wrapping_add(3);
        }
        pos += name_len;
        let Some(raw_size) = read_u32_le(data, &mut pos) else {
            break;
        };
        let size = (raw_size ^ key) as usize;
        key = key.wrapping_mul(7).wrapping_add(3);
        if pos.saturating_add(size) > data.len() {
            break;
        }
        let name = String::from_utf8_lossy(&name_bytes).to_string();
        if should_scan_rgss_file(&name) {
            let dec = decrypt_rgss_payload(&data[pos..pos + size], key);
            files.push((name, dec));
        }
        pos += size;
    }
    Ok(files)
}

// ======================= 轻量 Ruby Marshal 4.8 解析器 =======================

#[derive(Debug, Clone)]
pub enum MarshalVal {
    Nil,
    Bool(bool),
    Int(i64),
    Float(String),
    Str(String),
    Symbol(String),
    Array(Vec<MarshalVal>),
    Hash(Vec<(MarshalVal, MarshalVal)>),
    Object {
        class_name: String,
        ivars: Vec<(String, MarshalVal)>,
    },
    Opaque,
}

struct MarshalReader<'a> {
    data: &'a [u8],
    pos: usize,
    symbols: Vec<String>,
    objects: Vec<MarshalVal>,
}

impl<'a> MarshalReader<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self {
            data,
            pos: 0,
            symbols: Vec::new(),
            objects: Vec::new(),
        }
    }

    fn read_u8(&mut self) -> Result<u8, String> {
        if self.pos >= self.data.len() {
            return Err("Marshal EOF".to_string());
        }
        let b = self.data[self.pos];
        self.pos += 1;
        Ok(b)
    }

    fn read_bytes(&mut self, len: usize) -> Result<&'a [u8], String> {
        if self.pos.saturating_add(len) > self.data.len() {
            return Err("Marshal bytes EOF".to_string());
        }
        let slice = &self.data[self.pos..self.pos + len];
        self.pos += len;
        Ok(slice)
    }

    fn read_fixnum(&mut self) -> Result<i64, String> {
        let c = self.read_u8()? as i8;
        if c == 0 {
            return Ok(0);
        }
        if c >= 5 {
            return Ok((c as i64) - 5);
        }
        if c <= -5 {
            return Ok((c as i64) + 5);
        }
        if c > 0 {
            let n = c as usize;
            let bytes = self.read_bytes(n)?;
            let mut val: i64 = 0;
            for (i, &b) in bytes.iter().enumerate() {
                val |= (b as i64) << (i * 8);
            }
            Ok(val)
        } else {
            let n = (-c) as usize;
            let bytes = self.read_bytes(n)?;
            let mut val: i64 = -1;
            for (i, &b) in bytes.iter().enumerate() {
                let mask = !(0xFFi64 << (i * 8));
                val = (val & mask) | ((b as i64) << (i * 8));
            }
            Ok(val)
        }
    }

    fn read_symbol_only(&mut self) -> Result<String, String> {
        let tag = self.read_u8()?;
        match tag {
            b':' => {
                let len = self.read_fixnum()? as usize;
                let bs = self.read_bytes(len)?;
                let s = String::from_utf8_lossy(bs).to_string();
                self.symbols.push(s.clone());
                Ok(s)
            }
            b';' => {
                let idx = self.read_fixnum()? as usize;
                Ok(self.symbols.get(idx).cloned().unwrap_or_default())
            }
            _ => Err(format!("期望 Symbol 标签，实际收到 0x{tag:02x}")),
        }
    }

    fn push_obj(&mut self, val: MarshalVal) -> usize {
        let idx = self.objects.len();
        self.objects.push(val);
        idx
    }

    fn read_value(&mut self, depth: usize) -> Result<MarshalVal, String> {
        if depth > 64 {
            return Ok(MarshalVal::Opaque);
        }
        let tag = self.read_u8()?;
        match tag {
            b'0' => Ok(MarshalVal::Nil),
            b'T' => Ok(MarshalVal::Bool(true)),
            b'F' => Ok(MarshalVal::Bool(false)),
            b'i' => Ok(MarshalVal::Int(self.read_fixnum()?)),
            b':' => {
                let len = self.read_fixnum()? as usize;
                let bs = self.read_bytes(len)?;
                let s = String::from_utf8_lossy(bs).to_string();
                self.symbols.push(s.clone());
                Ok(MarshalVal::Symbol(s))
            }
            b';' => {
                let idx = self.read_fixnum()? as usize;
                Ok(MarshalVal::Symbol(
                    self.symbols.get(idx).cloned().unwrap_or_default(),
                ))
            }
            b'@' => {
                let idx = self.read_fixnum()? as usize;
                Ok(self.objects.get(idx).cloned().unwrap_or(MarshalVal::Opaque))
            }
            b'f' => {
                let len = self.read_fixnum()? as usize;
                let bs = self.read_bytes(len)?;
                let v = MarshalVal::Float(String::from_utf8_lossy(bs).to_string());
                self.push_obj(v.clone());
                Ok(v)
            }
            b'l' => {
                let _sign = self.read_u8()?;
                let len = (self.read_fixnum()? as usize).saturating_mul(2);
                let _ = self.read_bytes(len)?;
                let v = MarshalVal::Opaque;
                self.push_obj(v.clone());
                Ok(v)
            }
            b'"' => {
                let len = self.read_fixnum()? as usize;
                let bs = self.read_bytes(len)?;
                let s = String::from_utf8_lossy(bs).to_string();
                let v = MarshalVal::Str(s);
                self.push_obj(v.clone());
                Ok(v)
            }
            b'I' => {
                // IVAR 包装对象（Ruby 1.9+ 字符串常带 :E => true 表示 UTF-8）
                let inner = self.read_value(depth + 1)?;
                let ivar_count = self.read_fixnum()? as usize;
                for _ in 0..ivar_count {
                    let _k = self.read_symbol_only()?;
                    let _v = self.read_value(depth + 1)?;
                }
                Ok(inner)
            }
            b'[' => {
                let slot = self.push_obj(MarshalVal::Opaque);
                let len = self.read_fixnum()? as usize;
                let mut arr = Vec::with_capacity(len.min(4096));
                for _ in 0..len {
                    arr.push(self.read_value(depth + 1)?);
                }
                let v = MarshalVal::Array(arr);
                self.objects[slot] = v.clone();
                Ok(v)
            }
            b'{' | b'}' => {
                let slot = self.push_obj(MarshalVal::Opaque);
                let len = self.read_fixnum()? as usize;
                let mut pairs = Vec::with_capacity(len.min(2048));
                for _ in 0..len {
                    let k = self.read_value(depth + 1)?;
                    let v = self.read_value(depth + 1)?;
                    pairs.push((k, v));
                }
                if tag == b'}' {
                    let _default_val = self.read_value(depth + 1)?;
                }
                let v = MarshalVal::Hash(pairs);
                self.objects[slot] = v.clone();
                Ok(v)
            }
            b'o' => {
                let slot = self.push_obj(MarshalVal::Opaque);
                let class_name = self.read_symbol_only()?;
                let ivar_count = self.read_fixnum()? as usize;
                let mut ivars = Vec::with_capacity(ivar_count.min(128));
                for _ in 0..ivar_count {
                    let k = self.read_symbol_only()?;
                    let v = self.read_value(depth + 1)?;
                    ivars.push((k, v));
                }
                let v = MarshalVal::Object { class_name, ivars };
                self.objects[slot] = v.clone();
                Ok(v)
            }
            b'u' => {
                // UserDef (_dump)，如 Table / Tone / Color
                let slot = self.push_obj(MarshalVal::Opaque);
                let _class_name = self.read_symbol_only()?;
                let len = self.read_fixnum()? as usize;
                let _ = self.read_bytes(len)?;
                self.objects[slot] = MarshalVal::Opaque;
                Ok(MarshalVal::Opaque)
            }
            b'U' => {
                let slot = self.push_obj(MarshalVal::Opaque);
                let _class_name = self.read_symbol_only()?;
                let inner = self.read_value(depth + 1)?;
                self.objects[slot] = inner.clone();
                Ok(inner)
            }
            b'C' => {
                let _class_name = self.read_symbol_only()?;
                self.read_value(depth + 1)
            }
            b'e' => {
                let _mod_name = self.read_symbol_only()?;
                self.read_value(depth + 1)
            }
            b'S' => {
                let slot = self.push_obj(MarshalVal::Opaque);
                let class_name = self.read_symbol_only()?;
                let count = self.read_fixnum()? as usize;
                let mut ivars = Vec::with_capacity(count.min(64));
                for _ in 0..count {
                    let k = self.read_symbol_only()?;
                    let v = self.read_value(depth + 1)?;
                    ivars.push((k, v));
                }
                let v = MarshalVal::Object { class_name, ivars };
                self.objects[slot] = v.clone();
                Ok(v)
            }
            b'/' => {
                let len = self.read_fixnum()? as usize;
                let _ = self.read_bytes(len)?;
                let _opts = self.read_u8()?;
                self.push_obj(MarshalVal::Opaque);
                Ok(MarshalVal::Opaque)
            }
            b'c' | b'm' | b'M' => {
                let len = self.read_fixnum()? as usize;
                let _ = self.read_bytes(len)?;
                self.push_obj(MarshalVal::Opaque);
                Ok(MarshalVal::Opaque)
            }
            other => Err(format!("不支持的 Marshal 标签: 0x{other:02x}")),
        }
    }
}

pub fn parse_ruby_marshal(bytes: &[u8]) -> Result<MarshalVal, String> {
    if bytes.len() < 3 || bytes[0] != 4 || bytes[1] != 8 {
        return Err("不是有效的 Ruby Marshal 4.8 数据".to_string());
    }
    let mut reader = MarshalReader::new(&bytes[2..]);
    reader.read_value(0)
}

fn get_ivar<'a>(ivars: &'a [(String, MarshalVal)], name: &str) -> Option<&'a MarshalVal> {
    ivars.iter().find(|(k, _)| k == name).map(|(_, v)| v)
}

fn extract_event_list(list: &[MarshalVal], out: &mut OrderedTexts) {
    let mut idx = 0;
    while idx < list.len() {
        if let MarshalVal::Object { class_name, ivars } = &list[idx] {
            if class_name.ends_with("EventCommand") {
                let code = match get_ivar(ivars, "@code") {
                    Some(MarshalVal::Int(c)) => *c,
                    _ => 0,
                };
                if code == 401 || code == 405 {
                    let mut block = Vec::new();
                    while idx < list.len() {
                        if let MarshalVal::Object { class_name: cn, ivars: iv } = &list[idx] {
                            let c2 = match get_ivar(iv, "@code") {
                                Some(MarshalVal::Int(c)) => *c,
                                _ => 0,
                            };
                            if cn.ends_with("EventCommand") && c2 == code {
                                if let Some(MarshalVal::Array(params)) = get_ivar(iv, "@parameters") {
                                    if let Some(MarshalVal::Str(s)) = params.first() {
                                        block.push(s.clone());
                                    }
                                }
                                idx += 1;
                                continue;
                            }
                        }
                        break;
                    }
                    if block.len() == 1 {
                        out.push(&block[0]);
                    } else if block.len() > 1 {
                        // 多行对话仅按整段 \n 合并提取一次（与 Game_Message#all_text 1:1 匹配），
                        // 避免逐行重复提取使总词条量翻倍并破坏上下文连贯性
                        out.push(&block.join("\n"));
                    }
                    continue;
                } else if code == 102 {
                    if let Some(MarshalVal::Array(params)) = get_ivar(ivars, "@parameters") {
                        if let Some(MarshalVal::Array(choices)) = params.first() {
                            for ch in choices {
                                if let MarshalVal::Str(s) = ch {
                                    out.push(s);
                                }
                            }
                        }
                    }
                } else if code == 320 || code == 324 {
                    // 变更角色名 / 称号
                    if let Some(MarshalVal::Array(params)) = get_ivar(ivars, "@parameters") {
                        if let Some(MarshalVal::Str(s)) = params.get(1) {
                            out.push(s);
                        }
                    }
                }
            }
        }
        idx += 1;
    }
}

fn extract_from_marshal(file_name: &str, val: &MarshalVal, out: &mut OrderedTexts) {
    match val {
        MarshalVal::Array(arr) => {
            for item in arr {
                extract_from_marshal(file_name, item, out);
            }
        }
        MarshalVal::Hash(pairs) => {
            for (_, v) in pairs {
                extract_from_marshal(file_name, v, out);
            }
        }
        MarshalVal::Object { class_name, ivars } => {
            let is_event_or_map = class_name.ends_with("::Event") || class_name.ends_with("::Map");
            if class_name.ends_with("::System") {
                if let Some(MarshalVal::Str(title)) = get_ivar(ivars, "@game_title") {
                    out.push(title);
                }
                if let Some(MarshalVal::Str(curr)) = get_ivar(ivars, "@currency_unit") {
                    out.push(curr);
                }
                for key in ["@elements", "@skill_types", "@weapon_types", "@armor_types"] {
                    if let Some(MarshalVal::Array(arr)) = get_ivar(ivars, key) {
                        for item in arr {
                            if let MarshalVal::Str(s) = item {
                                out.push(s);
                            }
                        }
                    }
                }
                if let Some(terms) = get_ivar(ivars, "@terms") {
                    extract_from_marshal(file_name, terms, out);
                }
                return;
            }
            if class_name.ends_with("::Terms") || class_name.ends_with("::Words") {
                for (_, v) in ivars {
                    match v {
                        MarshalVal::Str(s) => out.push(s),
                        MarshalVal::Array(arr) => {
                            for item in arr {
                                if let MarshalVal::Str(s) = item {
                                    out.push(s);
                                }
                            }
                        }
                        _ => {}
                    }
                }
                return;
            }
            if !is_event_or_map {
                for field in [
                    "@name",
                    "@description",
                    "@nickname",
                    "@profile",
                    "@message1",
                    "@message2",
                    "@message3",
                    "@message4",
                ] {
                    if let Some(MarshalVal::Str(s)) = get_ivar(ivars, field) {
                        out.push(s);
                    }
                }
            }
            if let Some(MarshalVal::Array(list)) = get_ivar(ivars, "@list") {
                extract_event_list(list, out);
            }
            for (k, v) in ivars {
                if matches!(k.as_str(), "@events" | "@pages" | "@display_name") {
                    if let MarshalVal::Str(s) = v {
                        out.push(s);
                    } else {
                        extract_from_marshal(file_name, v, out);
                    }
                }
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_rgssad_v3_and_marshal_extract() {
        // 构造一个迷你 Marshal 4.8 数组，包含一个 RPG::EventCommand (code=401, parameters=["こんにちは"])
        let mut m = vec![4u8, 8u8];
        m.push(b'[');
        m.push(6); // len = 1 (fixnum 1 -> 1+5=6)
        m.push(b'o');
        // Symbol "RPG::EventCommand" (len 17 -> 22)
        m.push(b':');
        m.push(17 + 5);
        m.extend_from_slice(b"RPG::EventCommand");
        m.push(2 + 5); // 2 ivars
        // @code => 401
        m.push(b':');
        m.push(5 + 5);
        m.extend_from_slice(b"@code");
        m.push(b'i');
        m.push(2); // 2-byte positive int
        m.extend_from_slice(&401u16.to_le_bytes());
        // @parameters => ["こんにちは"]
        m.push(b':');
        m.push(11 + 5);
        m.extend_from_slice(b"@parameters");
        m.push(b'[');
        m.push(1 + 5);
        m.push(b'"');
        let txt = "こんにちは".as_bytes();
        m.push((txt.len() as u8) + 5);
        m.extend_from_slice(txt);

        // 打包成 RGSSAD v3
        let base_key: u32 = 0x12345678;
        let master_key = base_key.wrapping_mul(9).wrapping_add(3);
        let mk_bytes = master_key.to_le_bytes();
        let file_key: u32 = 0x00ABCDEF;
        let name = b"Data/Map001.rvdata2";
        let payload_offset: u32 = 8 + 4 + 16 + name.len() as u32 + 4;

        let mut arc = Vec::new();
        arc.extend_from_slice(b"RGSSAD\0\x03");
        arc.extend_from_slice(&base_key.to_le_bytes());
        arc.extend_from_slice(&(payload_offset ^ master_key).to_le_bytes());
        arc.extend_from_slice(&((m.len() as u32) ^ master_key).to_le_bytes());
        arc.extend_from_slice(&(file_key ^ master_key).to_le_bytes());
        arc.extend_from_slice(&((name.len() as u32) ^ master_key).to_le_bytes());
        for (i, &b) in name.iter().enumerate() {
            arc.push(b ^ mk_bytes[i % 4]);
        }
        // end marker: offset = 0 ^ master_key
        arc.extend_from_slice(&(0u32 ^ master_key).to_le_bytes());
        // encrypted payload
        let enc = decrypt_rgss_payload(&m, file_key);
        arc.extend_from_slice(&enc);

        let unpacked = unpack_rgss_archive(&arc).expect("unpack v3");
        assert_eq!(unpacked.len(), 1);
        assert_eq!(unpacked[0].0, "Data/Map001.rvdata2");
        let parsed = parse_ruby_marshal(&unpacked[0].1).expect("parse marshal");
        let mut out = OrderedTexts::default();
        if let MarshalVal::Array(arr) = &parsed {
            extract_event_list(arr, &mut out);
        }
        assert_eq!(out.into_vec(), vec!["こんにちは".to_string()]);
    }
}
