use serde::{Deserialize, Serialize};
use std::process::Command;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum MemValueType {
    I32,
    I64,
    F32,
    F64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MemMatch {
    pub address: String,
    pub value: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MemScanResult {
    pub total_count: usize,
    pub preview: Vec<MemMatch>,
}

pub struct MemScanSession {
    pub pid: u32,
    pub value_type: MemValueType,
    pub addresses: Vec<(usize, Vec<u8>)>,
}

fn parse_target_bytes(value_type: &MemValueType, value_str: &str) -> Result<Vec<u8>, String> {
    let s = value_str.trim();
    match value_type {
        MemValueType::I32 => s
            .parse::<i32>()
            .map(|v| v.to_le_bytes().to_vec())
            .map_err(|_| "请输入有效的 32 位整数".to_string()),
        MemValueType::I64 => s
            .parse::<i64>()
            .map(|v| v.to_le_bytes().to_vec())
            .map_err(|_| "请输入有效的 64 位整数".to_string()),
        MemValueType::F32 => s
            .parse::<f32>()
            .map(|v| v.to_le_bytes().to_vec())
            .map_err(|_| "请输入有效的单精度浮点数".to_string()),
        MemValueType::F64 => s
            .parse::<f64>()
            .map(|v| v.to_le_bytes().to_vec())
            .map_err(|_| "请输入有效的双精度浮点数".to_string()),
    }
}

fn format_bytes(value_type: &MemValueType, bytes: &[u8]) -> String {
    match value_type {
        MemValueType::I32 if bytes.len() >= 4 => {
            i32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]).to_string()
        }
        MemValueType::I64 if bytes.len() >= 8 => {
            i64::from_le_bytes(bytes[0..8].try_into().unwrap_or([0; 8])).to_string()
        }
        MemValueType::F32 if bytes.len() >= 4 => {
            format!("{:.3}", f32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
        }
        MemValueType::F64 if bytes.len() >= 8 => {
            format!("{:.3}", f64::from_le_bytes(bytes[0..8].try_into().unwrap_or([0; 8])))
        }
        _ => "?".to_string(),
    }
}

#[cfg(target_os = "windows")]
mod win_mem {
    use super::*;
    use core::ffi::c_void;

    const PROCESS_VM_READ: u32 = 0x0010;
    const PROCESS_VM_WRITE: u32 = 0x0020;
    const PROCESS_VM_OPERATION: u32 = 0x0008;
    const PROCESS_QUERY_INFORMATION: u32 = 0x0400;
    const MEM_COMMIT: u32 = 0x1000;
    const PAGE_READWRITE: u32 = 0x04;
    const PAGE_EXECUTE_READWRITE: u32 = 0x40;

    #[repr(C)]
    struct MemoryBasicInformation {
        base_address: *mut c_void,
        allocation_base: *mut c_void,
        allocation_protect: u32,
        partition_id: u16,
        region_size: usize,
        state: u32,
        protect: u32,
        mem_type: u32,
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn OpenProcess(access: u32, inherit: i32, pid: u32) -> *mut c_void;
        fn IsWow64Process(proc_handle: *mut c_void, wow64: *mut i32) -> i32;
        fn VirtualQueryEx(
            proc_handle: *mut c_void,
            addr: *const c_void,
            buf: *mut MemoryBasicInformation,
            len: usize,
        ) -> usize;
        fn ReadProcessMemory(
            proc_handle: *mut c_void,
            base: *const c_void,
            buf: *mut c_void,
            size: usize,
            read: *mut usize,
        ) -> i32;
        fn WriteProcessMemory(
            proc_handle: *mut c_void,
            base: *mut c_void,
            buf: *const c_void,
            size: usize,
            written: *mut usize,
        ) -> i32;
        fn CloseHandle(handle: *mut c_void) -> i32;
    }

    pub fn first_scan(
        pid: u32,
        value_type: MemValueType,
        value_str: &str,
    ) -> Result<(MemScanSession, MemScanResult), String> {
        let target = parse_target_bytes(&value_type, value_str)?;
        let width = target.len();

        unsafe {
            let h_proc = OpenProcess(
                PROCESS_VM_READ | PROCESS_QUERY_INFORMATION,
                0,
                pid,
            );
            if h_proc.is_null() {
                return Err(format!("无法打开进程 [{pid}] 内存，请尝试以管理员身份运行"));
            }

            let mut is_wow64: i32 = 0;
            let max_addr: usize = if IsWow64Process(h_proc, &mut is_wow64) != 0 && is_wow64 != 0 {
                0x7FFF_FFFF
            } else {
                0x7FFF_FFFF_0000
            };
            let mut addr: usize = 0x10000;
            let mut mbi: MemoryBasicInformation = std::mem::zeroed();
            let mut hits: Vec<(usize, Vec<u8>)> = Vec::new();

            while addr < max_addr {
                let ret = VirtualQueryEx(
                    h_proc,
                    addr as *const c_void,
                    &mut mbi,
                    std::mem::size_of::<MemoryBasicInformation>(),
                );
                if ret == 0 {
                    break;
                }
                let region_base = mbi.base_address as usize;
                let region_size = mbi.region_size;
                let writable = mbi.state == MEM_COMMIT
                    && (mbi.protect == PAGE_READWRITE || mbi.protect == PAGE_EXECUTE_READWRITE);

                if writable && region_size > 0 && region_size <= 64 * 1024 * 1024 {
                    let mut buf = vec![0u8; region_size];
                    let mut bytes_read = 0usize;
                    if ReadProcessMemory(
                        h_proc,
                        region_base as *const c_void,
                        buf.as_mut_ptr() as *mut c_void,
                        region_size,
                        &mut bytes_read,
                    ) != 0
                        && bytes_read >= width
                    {
                        let slice = &buf[..bytes_read];
                        let mut i = 0;
                        while i + width <= slice.len() {
                            if &slice[i..i + width] == target.as_slice() {
                                hits.push((region_base + i, target.clone()));
                                if hits.len() >= 200_000 {
                                    break;
                                }
                            }
                            i += 4.min(width);
                        }
                    }
                }

                addr = region_base.saturating_add(region_size.max(4096));
                if hits.len() >= 200_000 {
                    break;
                }
            }

            CloseHandle(h_proc);

            let preview = hits
                .iter()
                .take(200)
                .map(|(a, b)| MemMatch {
                    address: format!("0x{a:X}"),
                    value: format_bytes(&value_type, b),
                })
                .collect();

            let total_count = hits.len();
            Ok((
                MemScanSession {
                    pid,
                    value_type,
                    addresses: hits,
                },
                MemScanResult {
                    total_count,
                    preview,
                },
            ))
        }
    }

    pub fn next_scan(
        session: &mut MemScanSession,
        mode: &str,
        value_str: &str,
    ) -> Result<MemScanResult, String> {
        let exact_bytes = if mode == "exact" {
            Some(parse_target_bytes(&session.value_type, value_str)?)
        } else {
            None
        };
        let width = match session.value_type {
            MemValueType::I32 | MemValueType::F32 => 4,
            MemValueType::I64 | MemValueType::F64 => 8,
        };

        unsafe {
            let h_proc = OpenProcess(PROCESS_VM_READ, 0, session.pid);
            if h_proc.is_null() {
                return Err(format!("无法读取进程 [{}] 内存", session.pid));
            }

            let mut next_hits = Vec::new();
            let mut buf = vec![0u8; width];

            for (addr, old_bytes) in &session.addresses {
                let mut read = 0usize;
                if ReadProcessMemory(
                    h_proc,
                    *addr as *const c_void,
                    buf.as_mut_ptr() as *mut c_void,
                    width,
                    &mut read,
                ) != 0
                    && read == width
                {
                    let matched = match mode {
                        "exact" => exact_bytes.as_ref().map(|t| t == &buf).unwrap_or(false),
                        "increased" => compare_val(&session.value_type, &buf, old_bytes) > 0,
                        "decreased" => compare_val(&session.value_type, &buf, old_bytes) < 0,
                        _ => false,
                    };
                    if matched {
                        next_hits.push((*addr, buf.clone()));
                    }
                }
            }

            CloseHandle(h_proc);
            session.addresses = next_hits;

            let preview = session
                .addresses
                .iter()
                .take(200)
                .map(|(a, b)| MemMatch {
                    address: format!("0x{a:X}"),
                    value: format_bytes(&session.value_type, b),
                })
                .collect();

            Ok(MemScanResult {
                total_count: session.addresses.len(),
                preview,
            })
        }
    }

    pub fn write_value(
        pid: u32,
        value_type: &MemValueType,
        address_hex: &str,
        value_str: &str,
    ) -> Result<(), String> {
        let clean = address_hex.trim().trim_start_matches("0x").trim_start_matches("0X");
        let addr = usize::from_str_radix(clean, 16).map_err(|_| "无效的内存地址".to_string())?;
        let bytes = parse_target_bytes(value_type, value_str)?;

        unsafe {
            let h_proc = OpenProcess(PROCESS_VM_WRITE | PROCESS_VM_OPERATION, 0, pid);
            if h_proc.is_null() {
                return Err(format!("无法写入进程 [{pid}] 内存，请确认权限"));
            }
            let mut written = 0usize;
            let ok = WriteProcessMemory(
                h_proc,
                addr as *mut c_void,
                bytes.as_ptr() as *const c_void,
                bytes.len(),
                &mut written,
            );
            CloseHandle(h_proc);
            if ok == 0 {
                return Err("WriteProcessMemory 写入失败".to_string());
            }
        }
        Ok(())
    }

    fn compare_val(vt: &MemValueType, cur: &[u8], old: &[u8]) -> i8 {
        match vt {
            MemValueType::I32 => {
                let a = i32::from_le_bytes(cur[0..4].try_into().unwrap_or([0; 4]));
                let b = i32::from_le_bytes(old[0..4].try_into().unwrap_or([0; 4]));
                a.cmp(&b) as i8
            }
            MemValueType::I64 => {
                let a = i64::from_le_bytes(cur[0..8].try_into().unwrap_or([0; 8]));
                let b = i64::from_le_bytes(old[0..8].try_into().unwrap_or([0; 8]));
                a.cmp(&b) as i8
            }
            MemValueType::F32 => {
                let a = f32::from_le_bytes(cur[0..4].try_into().unwrap_or([0; 4]));
                let b = f32::from_le_bytes(old[0..4].try_into().unwrap_or([0; 4]));
                if a > b { 1 } else if a < b { -1 } else { 0 }
            }
            MemValueType::F64 => {
                let a = f64::from_le_bytes(cur[0..8].try_into().unwrap_or([0; 8]));
                let b = f64::from_le_bytes(old[0..8].try_into().unwrap_or([0; 8]));
                if a > b { 1 } else if a < b { -1 } else { 0 }
            }
        }
    }
}

pub fn mem_first_scan(
    pid: u32,
    value_type: MemValueType,
    value_str: &str,
) -> Result<(MemScanSession, MemScanResult), String> {
    #[cfg(target_os = "windows")]
    {
        return win_mem::first_scan(pid, value_type, value_str);
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (pid, value_type, value_str);
        Err("CE 内存扫描修改器仅在 Windows 平台可用".to_string())
    }
}

pub fn mem_next_scan(
    session: &mut MemScanSession,
    mode: &str,
    value_str: &str,
) -> Result<MemScanResult, String> {
    #[cfg(target_os = "windows")]
    {
        return win_mem::next_scan(session, mode, value_str);
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (session, mode, value_str);
        Err("CE 内存扫描修改器仅在 Windows 平台可用".to_string())
    }
}

pub fn mem_write_value(
    pid: u32,
    value_type: &MemValueType,
    address_hex: &str,
    value_str: &str,
) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        return win_mem::write_value(pid, value_type, address_hex, value_str);
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (pid, value_type, address_hex, value_str);
        Err("CE 内存写入仅在 Windows 平台可用".to_string())
    }
}

pub fn launch_external_ce(ce_path: &str) -> Result<(), String> {
    if !std::path::Path::new(ce_path).exists() {
        return Err(format!("未找到 Cheat Engine 可执行文件: {ce_path}"));
    }
    Command::new(ce_path)
        .spawn()
        .map_err(|e| format!("启动 Cheat Engine 失败: {e}"))?;
    Ok(())
}
