use serde::{Deserialize, Serialize};
use std::process::Command;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProcessInfo {
    pub pid: u32,
    pub name: String,
    pub title: String,
}

/// 枚举当前系统运行中的进程（用于附加到已启动的游戏）
pub fn list_running_processes() -> Result<Vec<ProcessInfo>, String> {
    #[cfg(target_os = "windows")]
    {
        let out = Command::new("tasklist")
            .args(["/FO", "CSV", "/NH", "/V"])
            .output()
            .map_err(|e| format!("枚举进程失败: {e}"))?;
        let text = String::from_utf8_lossy(&out.stdout);
        let ignored = [
            "system", "idle", "registry", "smss.exe", "csrss.exe", "wininit.exe",
            "services.exe", "lsass.exe", "svchost.exe", "fontdrvhost.exe", "dwm.exe",
            "conhost.exe", "sihost.exe", "ctfmon.exe", "runtimebroker.exe", "dllhost.exe",
            "searchindexer.exe", "msmpeng.exe", "spoolsv.exe", "audiodg.exe", "wudfhost.exe",
        ];
        let mut list = Vec::new();
        for line in text.lines() {
            let cols: Vec<&str> = line.split("\",\"").collect();
            if cols.len() >= 9 {
                let name = cols[0].trim_matches('"').to_string();
                let pid = cols[1].trim_matches('"').parse::<u32>().unwrap_or(0);
                let raw_title = cols[8].trim_matches('"').trim();
                let title = if raw_title == "N/A" || raw_title == "暂缺" {
                    String::new()
                } else {
                    raw_title.to_string()
                };
                if pid > 0 && !name.is_empty() && !ignored.contains(&name.to_lowercase().as_str()) {
                    list.push(ProcessInfo { pid, name, title });
                }
            }
        }
        // 有窗口标题的进程置顶，方便快速找到游戏
        list.sort_by(|a, b| b.title.is_empty().cmp(&a.title.is_empty()).then(a.name.cmp(&b.name)));
        return Ok(list);
    }

    #[cfg(not(target_os = "windows"))]
    {
        let out = Command::new("ps")
            .args(["-eo", "pid=,comm="])
            .output()
            .map_err(|e| format!("枚举进程失败: {e}"))?;
        let text = String::from_utf8_lossy(&out.stdout);
        let mut list = Vec::new();
        for line in text.lines() {
            let trimmed = line.trim();
            if let Some((pid_str, comm)) = trimmed.split_once(char::is_whitespace) {
                if let Ok(pid) = pid_str.trim().parse::<u32>() {
                    let name = std::path::Path::new(comm.trim())
                        .file_name()
                        .map(|s| s.to_string_lossy().to_string())
                        .unwrap_or_else(|| comm.trim().to_string());
                    list.push(ProcessInfo {
                        pid,
                        name,
                        title: String::new(),
                    });
                }
            }
        }
        Ok(list)
    }
}

/// Windows 平台标准 LoadLibraryW 远程线程 DLL 注入器（含真实 HMODULE 校验、GetLastError 与存活检查）
#[cfg(target_os = "windows")]
pub fn inject_dll_into_pid(pid: u32, dll_path: &str) -> Result<String, String> {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use std::ptr::null_mut;

    const PROCESS_INJECT_ACCESS: u32 = 0x0002 | 0x0400 | 0x0008 | 0x0020 | 0x0010;
    const MEM_COMMIT_RESERVE: u32 = 0x3000;
    const PAGE_READWRITE: u32 = 0x04;
    const STILL_ACTIVE: u32 = 259;

    #[link(name = "kernel32")]
    extern "system" {
        fn GetLastError() -> u32;
        fn OpenProcess(access: u32, inherit: i32, pid: u32) -> *mut core::ffi::c_void;
        fn IsWow64Process(proc_handle: *mut core::ffi::c_void, wow64: *mut i32) -> i32;
        fn GetExitCodeProcess(proc_handle: *mut core::ffi::c_void, exit_code: *mut u32) -> i32;
        fn VirtualAllocEx(
            proc_handle: *mut core::ffi::c_void,
            addr: *mut core::ffi::c_void,
            size: usize,
            alloc_type: u32,
            protect: u32,
        ) -> *mut core::ffi::c_void;
        fn VirtualFreeEx(
            proc_handle: *mut core::ffi::c_void,
            addr: *mut core::ffi::c_void,
            size: usize,
            free_type: u32,
        ) -> i32;
        fn WriteProcessMemory(
            proc_handle: *mut core::ffi::c_void,
            base: *mut core::ffi::c_void,
            buf: *const core::ffi::c_void,
            size: usize,
            written: *mut usize,
        ) -> i32;
        fn GetModuleHandleW(name: *const u16) -> *mut core::ffi::c_void;
        fn GetProcAddress(module: *mut core::ffi::c_void, name: *const u8) -> *mut core::ffi::c_void;
        fn CreateRemoteThread(
            proc_handle: *mut core::ffi::c_void,
            sec: *mut core::ffi::c_void,
            stack: usize,
            start: *mut core::ffi::c_void,
            param: *mut core::ffi::c_void,
            flags: u32,
            tid: *mut u32,
        ) -> *mut core::ffi::c_void;
        fn WaitForSingleObject(handle: *mut core::ffi::c_void, ms: u32) -> u32;
        fn GetExitCodeThread(handle: *mut core::ffi::c_void, exit_code: *mut u32) -> i32;
        fn CloseHandle(handle: *mut core::ffi::c_void) -> i32;
    }

    if !std::path::Path::new(dll_path).exists() {
        return Err(format!("DLL 不存在: {dll_path}"));
    }

    let wide_dll: Vec<u16> = OsStr::new(dll_path)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let byte_len = wide_dll.len() * 2;

    let inject_detail: String;
    unsafe {
        let h_proc = OpenProcess(PROCESS_INJECT_ACCESS, 0, pid);
        if h_proc.is_null() {
            let err = GetLastError();
            return Err(format!(
                "OpenProcess(pid={pid}) 失败: GetLastError={err}（请确认游戏仍在运行且权限匹配）"
            ));
        }

        let mut proc_exit: u32 = 0;
        if GetExitCodeProcess(h_proc, &mut proc_exit) != 0 && proc_exit != STILL_ACTIVE {
            CloseHandle(h_proc);
            return Err(format!(
                "目标进程 pid={pid} 在注入前已退出，ExitCode=0x{proc_exit:08X}"
            ));
        }

        // 若目标为 32 位进程 (WoW64)，委托 tc-inject32.exe 并完整捕获 stdout/stderr 与退出码
        let mut is_wow64: i32 = 0;
        if IsWow64Process(h_proc, &mut is_wow64) != 0 && is_wow64 != 0 {
            let exe_dir = std::env::current_exe()
                .ok()
                .and_then(|p| p.parent().map(|d| d.to_path_buf()))
                .unwrap_or_else(|| std::path::PathBuf::from("."));
            let helper = [
                exe_dir.join("tc-inject32.exe"),
                exe_dir.join("resources").join("tc-inject32.exe"),
            ]
            .into_iter()
            .find(|p| p.exists())
            .ok_or_else(|| {
                CloseHandle(h_proc);
                "目标进程为 32 位 (WoW64)，但未找到配套的 tc-inject32.exe 注入助手".to_string()
            })?;

            let out = Command::new(&helper)
                .args([pid.to_string(), dll_path.to_string()])
                .output()
                .map_err(|e| {
                    CloseHandle(h_proc);
                    format!("启动 {} 失败: {e}", helper.display())
                })?;
            let stdout_str = String::from_utf8_lossy(&out.stdout).trim().to_string();
            let stderr_str = String::from_utf8_lossy(&out.stderr).trim().to_string();
            if !out.status.success() {
                CloseHandle(h_proc);
                return Err(format!(
                    "tc-inject32 失败 (exit={:?}): {} {}",
                    out.status.code(),
                    stderr_str,
                    stdout_str
                )
                .trim()
                .to_string());
            }
            inject_detail = format!("arch=x86(WoW64) helper={} {}", helper.display(), stdout_str);
        } else {
            let remote_mem =
                VirtualAllocEx(h_proc, null_mut(), byte_len, MEM_COMMIT_RESERVE, PAGE_READWRITE);
            if remote_mem.is_null() {
                let err = GetLastError();
                CloseHandle(h_proc);
                return Err(format!("VirtualAllocEx 失败: GetLastError={err}"));
            }
            let mut written = 0usize;
            if WriteProcessMemory(
                h_proc,
                remote_mem,
                wide_dll.as_ptr() as *const _,
                byte_len,
                &mut written,
            ) == 0
                || written != byte_len
            {
                let err = GetLastError();
                VirtualFreeEx(h_proc, remote_mem, 0, 0x8000);
                CloseHandle(h_proc);
                return Err(format!(
                    "WriteProcessMemory 失败: GetLastError={err}, written={written}/{byte_len}"
                ));
            }

            let k32_name: Vec<u16> = OsStr::new("kernel32.dll\0").encode_wide().collect();
            let h_k32 = GetModuleHandleW(k32_name.as_ptr());
            let load_lib = GetProcAddress(h_k32, b"LoadLibraryW\0".as_ptr());
            if load_lib.is_null() {
                let err = GetLastError();
                VirtualFreeEx(h_proc, remote_mem, 0, 0x8000);
                CloseHandle(h_proc);
                return Err(format!("GetProcAddress(LoadLibraryW) 失败: GetLastError={err}"));
            }

            let mut tid: u32 = 0;
            let h_thread =
                CreateRemoteThread(h_proc, null_mut(), 0, load_lib, remote_mem, 0, &mut tid);
            if h_thread.is_null() {
                let err = GetLastError();
                VirtualFreeEx(h_proc, remote_mem, 0, 0x8000);
                CloseHandle(h_proc);
                return Err(format!("CreateRemoteThread 失败: GetLastError={err}"));
            }
            let wait_res = WaitForSingleObject(h_thread, 8000);
            let mut exit_code: u32 = 0;
            let got_exit = GetExitCodeThread(h_thread, &mut exit_code);
            CloseHandle(h_thread);
            VirtualFreeEx(h_proc, remote_mem, 0, 0x8000);

            if wait_res != 0 {
                CloseHandle(h_proc);
                return Err(format!(
                    "CreateRemoteThread 等待超时/异常: WaitForSingleObject={wait_res}, tid={tid}"
                ));
            }
            if got_exit == 0 || exit_code == 0 {
                CloseHandle(h_proc);
                return Err(format!(
                    "远程 LoadLibraryW 返回 NULL (HMODULE=0x{exit_code:08X}, tid={tid})，DLL 未加载进目标进程"
                ));
            }
            inject_detail = format!("arch=x64 LoadLibraryW HMODULE_LOW=0x{exit_code:08X} tid={tid}");
        }

        // 注入后等待 300ms 复检目标进程是否存活，防止 DLL 崩溃导致假阳性
        std::thread::sleep(std::time::Duration::from_millis(300));
        let mut after_exit: u32 = 0;
        if GetExitCodeProcess(h_proc, &mut after_exit) != 0 && after_exit != STILL_ACTIVE {
            CloseHandle(h_proc);
            return Err(format!(
                "注入后目标进程异常崩溃/退出！ExitCode=0x{after_exit:08X}（{inject_detail}）"
            ));
        }
        CloseHandle(h_proc);
    }

    Ok(inject_detail)
}

#[cfg(not(target_os = "windows"))]
pub fn inject_dll_into_pid(_pid: u32, _dll_path: &str) -> Result<String, String> {
    Err("原生 DLL 远程线程注入仅在 Windows 平台可用".to_string())
}

/// 实查目标进程存活状态、位数与已加载关键模块（用于真·底层诊断报告）
#[cfg(target_os = "windows")]
pub fn inspect_process_diagnostics(pid: u32) -> String {
    use std::ffi::OsString;
    use std::os::windows::ffi::OsStringExt;

    const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;
    const STILL_ACTIVE: u32 = 259;
    const TH32CS_SNAPMODULE: u32 = 0x0000_0008;
    const TH32CS_SNAPMODULE32: u32 = 0x0000_0010;
    const INVALID_HANDLE_VALUE: *mut core::ffi::c_void = -1isize as *mut core::ffi::c_void;

    #[repr(C)]
    struct ModuleEntry32W {
        dw_size: u32,
        th32_module_id: u32,
        th32_process_id: u32,
        glblcnt_usage: u32,
        proccnt_usage: u32,
        mod_base_addr: *mut u8,
        mod_base_size: u32,
        h_module: *mut core::ffi::c_void,
        sz_module: [u16; 256],
        sz_exe_path: [u16; 260],
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn GetLastError() -> u32;
        fn OpenProcess(access: u32, inherit: i32, pid: u32) -> *mut core::ffi::c_void;
        fn IsWow64Process(proc_handle: *mut core::ffi::c_void, wow64: *mut i32) -> i32;
        fn GetExitCodeProcess(proc_handle: *mut core::ffi::c_void, exit_code: *mut u32) -> i32;
        fn CreateToolhelp32Snapshot(flags: u32, pid: u32) -> *mut core::ffi::c_void;
        fn Module32FirstW(snap: *mut core::ffi::c_void, me: *mut ModuleEntry32W) -> i32;
        fn Module32NextW(snap: *mut core::ffi::c_void, me: *mut ModuleEntry32W) -> i32;
        fn CloseHandle(handle: *mut core::ffi::c_void) -> i32;
    }

    let mut out = String::new();
    unsafe {
        let h_proc = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h_proc.is_null() {
            out.push_str(&format!(
                "PID {pid}: OpenProcess failed (GetLastError={}) — 进程可能已退出或权限不足\n",
                GetLastError()
            ));
            return out;
        }
        let mut exit_code: u32 = 0;
        let alive = GetExitCodeProcess(h_proc, &mut exit_code) != 0 && exit_code == STILL_ACTIVE;
        let mut wow64: i32 = 0;
        let arch = if IsWow64Process(h_proc, &mut wow64) != 0 && wow64 != 0 {
            "x86 (WoW64)"
        } else {
            "x64"
        };
        CloseHandle(h_proc);

        out.push_str(&format!(
            "PID {pid}: alive={alive}, exitCode=0x{exit_code:08X}, arch={arch}\n"
        ));
        if !alive {
            return out;
        }

        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPMODULE | TH32CS_SNAPMODULE32, pid);
        if snap == INVALID_HANDLE_VALUE || snap.is_null() {
            out.push_str(&format!(
                "  CreateToolhelp32Snapshot(SNAPMODULE) failed: GetLastError={}\n",
                GetLastError()
            ));
            return out;
        }

        let mut me: ModuleEntry32W = std::mem::zeroed();
        me.dw_size = std::mem::size_of::<ModuleEntry32W>() as u32;
        let mut total_mods = 0usize;
        let mut interesting = Vec::new();
        if Module32FirstW(snap, &mut me) != 0 {
            loop {
                total_mods += 1;
                let end = me.sz_module.iter().position(|&c| c == 0).unwrap_or(256);
                let name = OsString::from_wide(&me.sz_module[..end])
                    .to_string_lossy()
                    .to_string();
                let low = name.to_ascii_lowercase();
                if low.contains("tcnative")
                    || low.contains("rgss")
                    || low.contains("unity")
                    || low.contains("gameassembly")
                    || low.contains("mono")
                    || low.contains("nw.dll")
                    || low.contains("bepinex")
                    || low.contains("winhttp")
                    || low.contains("krkr")
                    || low.contains("python")
                    || low.ends_with(".exe")
                {
                    let pend = me.sz_exe_path.iter().position(|&c| c == 0).unwrap_or(260);
                    let path = OsString::from_wide(&me.sz_exe_path[..pend])
                        .to_string_lossy()
                        .to_string();
                    interesting.push(format!(
                        "  [MOD] {name} @ 0x{:X} ({} KB) -> {path}",
                        me.mod_base_addr as usize,
                        me.mod_base_size / 1024
                    ));
                }
                if Module32NextW(snap, &mut me) == 0 {
                    break;
                }
            }
        }
        CloseHandle(snap);
        out.push_str(&format!("  Loaded modules total: {total_mods}\n"));
        for line in interesting {
            out.push_str(&line);
            out.push('\n');
        }
    }
    out
}

#[cfg(not(target_os = "windows"))]
pub fn inspect_process_diagnostics(pid: u32) -> String {
    format!("PID {pid}: 进程模块诊断仅支持 Windows\n")
}
