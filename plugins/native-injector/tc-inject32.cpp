#include <windows.h>
#include <tlhelp32.h>
#include <cstdio>
#include <cwchar>

static void print_win32_err(const char* step, DWORD err) {
    char buf[512] = {0};
    FormatMessageA(
        FORMAT_MESSAGE_FROM_SYSTEM | FORMAT_MESSAGE_IGNORE_INSERTS,
        nullptr,
        err,
        MAKELANGID(LANG_NEUTRAL, SUBLANG_DEFAULT),
        buf,
        sizeof(buf) - 1,
        nullptr
    );
    // strip trailing \r\n
    for (int i = (int)strlen(buf) - 1; i >= 0 && (buf[i] == '\r' || buf[i] == '\n'); --i) {
        buf[i] = '\0';
    }
    fprintf(stderr, "[tc-inject32] FAIL %s: GetLastError=%lu (%s)\n", step, err, buf);
}

static HMODULE find_loaded_module(DWORD pid, const wchar_t* dllPath) {
    const wchar_t* baseName = wcsrchr(dllPath, L'\\');
    if (!baseName) baseName = wcsrchr(dllPath, L'/');
    baseName = baseName ? (baseName + 1) : dllPath;

    HANDLE snap = CreateToolhelp32Snapshot(TH32CS_SNAPMODULE | TH32CS_SNAPMODULE32, pid);
    if (snap == INVALID_HANDLE_VALUE) return nullptr;

    MODULEENTRY32W me{};
    me.dwSize = sizeof(me);
    HMODULE found = nullptr;
    if (Module32FirstW(snap, &me)) {
        do {
            if (_wcsicmp(me.szModule, baseName) == 0 || _wcsicmp(me.szExePath, dllPath) == 0) {
                found = me.hModule;
                break;
            }
        } while (Module32NextW(snap, &me));
    }
    CloseHandle(snap);
    return found;
}

int wmain(int argc, wchar_t* argv[]) {
    if (argc < 3) {
        fprintf(stderr, "Usage: tc-inject32.exe <pid> <dll_path>\n");
        return 1;
    }
    DWORD pid = (DWORD)_wtoi(argv[1]);
    const wchar_t* dllPath = argv[2];
    DWORD attrs = GetFileAttributesW(dllPath);
    if (pid == 0 || attrs == INVALID_FILE_ATTRIBUTES) {
        print_win32_err("GetFileAttributesW(dllPath)", GetLastError());
        return 2;
    }

    HANDLE hProc = OpenProcess(
        PROCESS_CREATE_THREAD | PROCESS_QUERY_INFORMATION | PROCESS_VM_OPERATION | PROCESS_VM_WRITE | PROCESS_VM_READ,
        FALSE,
        pid
    );
    if (!hProc) {
        print_win32_err("OpenProcess", GetLastError());
        return 3;
    }

    // 检查目标进程是否已经加载了该 DLL
    if (HMODULE already = find_loaded_module(pid, dllPath)) {
        printf("[tc-inject32] OK already loaded HMODULE=0x%p in PID=%lu\n", (void*)already, pid);
        CloseHandle(hProc);
        return 0;
    }

    SIZE_T byteLen = (wcslen(dllPath) + 1) * sizeof(wchar_t);
    LPVOID remoteMem = VirtualAllocEx(hProc, nullptr, byteLen, MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE);
    if (!remoteMem) {
        print_win32_err("VirtualAllocEx", GetLastError());
        CloseHandle(hProc);
        return 4;
    }

    SIZE_T written = 0;
    if (!WriteProcessMemory(hProc, remoteMem, dllPath, byteLen, &written) || written != byteLen) {
        print_win32_err("WriteProcessMemory", GetLastError());
        VirtualFreeEx(hProc, remoteMem, 0, MEM_RELEASE);
        CloseHandle(hProc);
        return 5;
    }

    HMODULE hK32 = GetModuleHandleW(L"kernel32.dll");
    LPTHREAD_START_ROUTINE loadLib = reinterpret_cast<LPTHREAD_START_ROUTINE>(GetProcAddress(hK32, "LoadLibraryW"));
    if (!loadLib) {
        print_win32_err("GetProcAddress(LoadLibraryW)", GetLastError());
        VirtualFreeEx(hProc, remoteMem, 0, MEM_RELEASE);
        CloseHandle(hProc);
        return 6;
    }

    DWORD remoteTid = 0;
    HANDLE hThread = CreateRemoteThread(hProc, nullptr, 0, loadLib, remoteMem, 0, &remoteTid);
    if (!hThread) {
        print_win32_err("CreateRemoteThread", GetLastError());
        VirtualFreeEx(hProc, remoteMem, 0, MEM_RELEASE);
        CloseHandle(hProc);
        return 7;
    }

    DWORD waitRes = WaitForSingleObject(hThread, 8000);
    DWORD exitCode = 0;
    BOOL gotExit = GetExitCodeThread(hThread, &exitCode);
    DWORD exitErr = gotExit ? 0 : GetLastError();

    CloseHandle(hThread);
    VirtualFreeEx(hProc, remoteMem, 0, MEM_RELEASE);
    CloseHandle(hProc);

    if (waitRes != WAIT_OBJECT_0) {
        fprintf(stderr, "[tc-inject32] FAIL WaitForSingleObject=%lu (tid=%lu)\n", waitRes, remoteTid);
        return 8;
    }
    if (!gotExit) {
        print_win32_err("GetExitCodeThread", exitErr);
        return 9;
    }

    HMODULE verified = find_loaded_module(pid, dllPath);
    if (exitCode == 0 || verified == nullptr) {
        fprintf(
            stderr,
            "[tc-inject32] FAIL LoadLibraryW returned HMODULE=0x%08lX (verified=%p, pid=%lu, tid=%lu, remoteMem=%p, loadLib=%p)\n",
            exitCode,
            (void*)verified,
            pid,
            remoteTid,
            remoteMem,
            (void*)loadLib
        );
        return 10;
    }

    printf(
        "[tc-inject32] OK injected HMODULE=0x%08lX verified=%p (pid=%lu, tid=%lu)\n",
        exitCode,
        (void*)verified,
        pid,
        remoteTid
    );
    return 0;
}
