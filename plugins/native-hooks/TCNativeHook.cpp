// Trans Console (TC-Next) 原生引擎 Hook DLL (x86 / x64)
// - RPG Maker XP / VX / VX Ace (RGSS1/2/3): 自动识别 RGSS*.dll，通过主线程 WndProc 子类化安全调用 RGSSEval
//   注入 Ruby 翻译层，并通过导出函数 TC_TranslateUTF8 零延迟直连本地字典缓存 + 实时 WS 翻译
// - Kirikiri 2 / Z 等非 RGSS 原生引擎: 安全边界校验 PE IAT Hook (严禁 OriginalFirstThunk==0 越界解引用)
// - 诊断日志: 仅当 .tcnext\debug_enabled 存在时记录底层模块基址、RGSSEval 返回值、Hook 命中统计与 WS 帧状态
#define WIN32_LEAN_AND_MEAN
#include <winsock2.h>
#include <ws2tcpip.h>
#include <windows.h>
#include <tlhelp32.h>
#include <atomic>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <deque>
#include <mutex>
#include <string>
#include <unordered_map>
#include <unordered_set>
#include <vector>

#pragma comment(lib, "ws2_32.lib")

namespace {
    constexpr UINT WM_TC_INJECT_RUBY = WM_APP + 0x77;

    std::mutex g_mtx;
    std::unordered_map<std::string, std::string> g_cache;
    std::unordered_set<std::string> g_translated_vals;
    // 记录服务端已尝试翻译但原样返回/无需再翻的文本，防止同一词条每帧重复进管线堆积
    std::unordered_set<std::string> g_skip_cache;
    // LIFO 优先队列（严格限容 40 条）：当前画面最新文字插队头，切场景时立刻清理旧场景积压
    std::deque<std::string> g_pending_q;
    std::unordered_set<std::string> g_pending_set;

    // 修改器指令双向队列（WS 线程收 -> RGSS 主线程安全执行 -> WS 线程回传快照/状态）
    std::deque<std::string> g_mod_cmd_q;
    std::deque<std::string> g_ws_out_q;
    std::atomic<uint32_t> g_mod_cmd_pending{0};
    std::atomic<uint32_t> g_ws_out_pending{0};

    std::atomic<bool> g_running{true};
    std::atomic<uint32_t> g_cache_version{1};
    std::atomic<uint32_t> g_scene_epoch{1};
    std::atomic<uint64_t> g_stat_calls{0};
    std::atomic<uint64_t> g_stat_hits{0};
    std::atomic<uint64_t> g_stat_queued{0};
    std::atomic<uint64_t> g_stat_ws_recv{0};

    HANDLE g_worker_thread = nullptr;
    HANDLE g_ws_thread = nullptr;
    std::wstring g_exe_dir_w;
    std::string g_exe_dir_acp;
    UINT g_host_acp = 936;
    std::wstring g_log_path_w;
    std::string g_engine_tag = "native_gdi";
    std::atomic<bool> g_is_wolf{false};

    // Wolf RPG / 原生引擎变速时钟（单调递增，切倍率不跳变）
    std::mutex g_clock_mtx;
    double g_speed_mult = 1.0;
    DWORD g_tgt_base_real = 0;
    double g_tgt_base_scaled = 0.0;
    bool g_tgt_inited = false;
    LARGE_INTEGER g_qpc_base_real{};
    double g_qpc_base_scaled = 0.0;
    bool g_qpc_inited = false;

    using FnRGSSEval = int(__cdecl*)(const char*);
    using FnRGSSErrorMessage = const char*(__cdecl*)();

    FnRGSSEval g_rgss_eval = nullptr;
    FnRGSSErrorMessage g_rgss_err_msg = nullptr;
    HWND g_game_hwnd = nullptr;
    WNDPROC g_orig_wndproc = nullptr;
    std::atomic<bool> g_ruby_injected{false};

    void hook_log(const std::string& msg) {
        if (g_log_path_w.empty()) return;
        FILE* fp = _wfopen(g_log_path_w.c_str(), L"ab");
        if (!fp) return;
        SYSTEMTIME st{};
        GetLocalTime(&st);
        fprintf(
            fp,
            "[%02d:%02d:%02d.%03d] [tid=%lu] %s\r\n",
            st.wHour,
            st.wMinute,
            st.wSecond,
            st.wMilliseconds,
            GetCurrentThreadId(),
            msg.c_str()
        );
        fclose(fp);
    }

    std::string wide_to_utf8(const wchar_t* wstr, int len) {
        if (!wstr || len == 0) return "";
        int sz = WideCharToMultiByte(CP_UTF8, 0, wstr, len, nullptr, 0, nullptr, nullptr);
        if (sz <= 0) return "";
        std::string out(sz, '\0');
        WideCharToMultiByte(CP_UTF8, 0, wstr, len, &out[0], sz, nullptr, nullptr);
        if (!out.empty() && out.back() == '\0') out.pop_back();
        return out;
    }

    std::wstring utf8_to_wide(const std::string& str) {
        if (str.empty()) return L"";
        int sz = MultiByteToWideChar(CP_UTF8, 0, str.data(), (int)str.size(), nullptr, 0);
        if (sz <= 0) return L"";
        std::wstring out(sz, L'\0');
        MultiByteToWideChar(CP_UTF8, 0, str.data(), (int)str.size(), &out[0], sz);
        return out;
    }

    std::wstring ansi_to_wide(const char* str, int len) {
        if (!str || len == 0) return L"";
        UINT cp = GetACP();
        int sz = MultiByteToWideChar(cp, 0, str, len, nullptr, 0);
        if (sz <= 0) {
            sz = MultiByteToWideChar(932, 0, str, len, nullptr, 0);
            cp = 932;
        }
        if (sz <= 0) return L"";
        std::wstring out(sz, L'\0');
        MultiByteToWideChar(cp, 0, str, len, &out[0], sz);
        return out;
    }

    std::string normalize_newlines(const std::string& s) {
        std::string out;
        out.reserve(s.size());
        for (size_t i = 0; i < s.size(); ++i) {
            if (s[i] == '\r' && i + 1 < s.size() && s[i + 1] == '\n') {
                out.push_back('\n');
                ++i;
            } else {
                out.push_back(s[i]);
            }
        }
        return out;
    }

    bool is_unescaped_quote(const std::string& s, size_t idx) {
        if (idx >= s.size() || s[idx] != '"') return false;
        size_t bs = 0;
        size_t p = idx;
        while (p > 0 && s[p - 1] == '\\') {
            ++bs;
            --p;
        }
        return (bs % 2) == 0;
    }

    std::string unescape_json(const std::string& s) {
        std::string out;
        out.reserve(s.size());
        for (size_t i = 0; i < s.size(); ++i) {
            if (s[i] == '\\' && i + 1 < s.size()) {
                char n = s[++i];
                if (n == 'n') out.push_back('\n');
                else if (n == 'r') out.push_back('\r');
                else if (n == 't') out.push_back('\t');
                else if (n == 'u' && i + 4 < s.size()) {
                    unsigned int cp = 0;
                    bool ok = true;
                    for (int k = 1; k <= 4; ++k) {
                        char ch = s[i + k];
                        cp <<= 4;
                        if (ch >= '0' && ch <= '9') cp |= (ch - '0');
                        else if (ch >= 'a' && ch <= 'f') cp |= (ch - 'a' + 10);
                        else if (ch >= 'A' && ch <= 'F') cp |= (ch - 'A' + 10);
                        else { ok = false; break; }
                    }
                    if (ok) {
                        i += 4;
                        wchar_t wc = (wchar_t)cp;
                        out += wide_to_utf8(&wc, 1);
                    } else {
                        out.push_back('u');
                    }
                } else {
                    out.push_back(n);
                }
            } else {
                out.push_back(s[i]);
            }
        }
        return out;
    }

    void insert_cache_entry_locked(const std::string& key, const std::string& val) {
        if (key.empty() || val.empty()) return;
        g_cache[key] = val;
        std::string norm = normalize_newlines(key);
        if (norm != key) {
            g_cache[norm] = val;
        }
        g_translated_vals.insert(val);
        std::string normVal = normalize_newlines(val);
        if (normVal != val) {
            g_translated_vals.insert(normVal);
        }
        // 多行译文按行拆入已译集合，防止对话框分行绘制时把已翻好的中文再次送回管线！
        size_t pos = 0;
        while (pos < normVal.size()) {
            size_t nl = normVal.find('\n', pos);
            std::string line = (nl == std::string::npos) ? normVal.substr(pos) : normVal.substr(pos, nl - pos);
            if (!line.empty()) {
                g_translated_vals.insert(line);
            }
            if (nl == std::string::npos) break;
            pos = nl + 1;
        }
        // 若该键仍在待翻队列中，立刻剔除避免浪费请求
        if (g_pending_set.erase(norm) > 0) {
            for (auto it = g_pending_q.begin(); it != g_pending_q.end(); ++it) {
                if (*it == norm) {
                    g_pending_q.erase(it);
                    break;
                }
            }
        }
    }

    void parse_flat_json_object(const std::string& json_str, size_t start_pos) {
        size_t pos = start_pos;
        std::lock_guard<std::mutex> lk(g_mtx);
        while (pos < json_str.size()) {
            size_t k1 = json_str.find('"', pos);
            if (k1 == std::string::npos) break;
            size_t k2 = k1 + 1;
            while (k2 < json_str.size() && !is_unescaped_quote(json_str, k2)) ++k2;
            if (k2 >= json_str.size()) break;
            size_t colon = json_str.find(':', k2 + 1);
            if (colon == std::string::npos) break;
            size_t v1 = json_str.find('"', colon + 1);
            if (v1 == std::string::npos) break;
            size_t v2 = v1 + 1;
            while (v2 < json_str.size() && !is_unescaped_quote(json_str, v2)) ++v2;
            if (v2 >= json_str.size()) break;
            std::string key = unescape_json(json_str.substr(k1 + 1, k2 - k1 - 1));
            std::string val = unescape_json(json_str.substr(v1 + 1, v2 - v1 - 1));
            insert_cache_entry_locked(key, val);
            pos = v2 + 1;
        }
    }

    void parse_kv_dict(const std::string& json_str) {
        size_t pos = json_str.find("\"dict\":{");
        if (pos == std::string::npos) return;
        parse_flat_json_object(json_str, pos + 8);
    }

    std::string escape_json(const std::string& s) {
        std::string out;
        out.reserve(s.size() + 8);
        for (unsigned char c : s) {
            if (c == '"') out += "\\\"";
            else if (c == '\\') out += "\\\\";
            else if (c == '\n') out += "\\n";
            else if (c == '\r') out += "\\r";
            else if (c == '\t') out += "\\t";
            else if (c >= 0x20) out.push_back((char)c);
        }
        return out;
    }

    std::string read_wide_file(const std::wstring& wpath, bool trim_tail) {
        FILE* fp = _wfopen(wpath.c_str(), L"rb");
        if (!fp) return "";
        fseek(fp, 0, SEEK_END);
        long sz = ftell(fp);
        if (sz <= 0 || sz > 64 * 1024 * 1024) {
            fclose(fp);
            return "";
        }
        fseek(fp, 0, SEEK_SET);
        std::string buf((size_t)sz, '\0');
        size_t got = fread(&buf[0], 1, (size_t)sz, fp);
        fclose(fp);
        buf.resize(got);
        if (trim_tail) {
            while (!buf.empty() && (buf.back() == '\n' || buf.back() == '\r' || buf.back() == ' ')) {
                buf.pop_back();
            }
        }
        return buf;
    }

    std::wstring get_exe_dir_w() {
        wchar_t exeBuf[MAX_PATH] = {0};
        GetModuleFileNameW(nullptr, exeBuf, MAX_PATH);
        std::wstring p(exeBuf);
        size_t slash = p.find_last_of(L"\\/");
        if (slash != std::wstring::npos) p = p.substr(0, slash);
        return p;
    }

    void load_offline_dict_w(const std::wstring& exeDirW) {
        DWORD t0 = GetTickCount();
        std::string raw = read_wide_file(exeDirW + L"\\.tcnext\\tc_next_dict.json", false);
        if (raw.empty()) {
            hook_log("offline dict: not found or empty");
            return;
        }
        size_t brace = raw.find('{');
        if (brace != std::string::npos) {
            parse_flat_json_object(raw, brace + 1);
        }
        DWORD dt = GetTickCount() - t0;
        hook_log("offline dict loaded: bytes=" + std::to_string(raw.size()) +
                 " entries=" + std::to_string(g_cache.size()) +
                 " elapsed_ms=" + std::to_string(dt));
    }

    bool is_simplified_cn_only_cp(uint32_t cp) {
        switch (cp) {
            case 0x8FD9: // 这
            case 0x4EEC: // 们
            case 0x4E2A: // 个
            case 0x4E3A: // 为
            case 0x8BF4: // 说
            case 0x8BF7: // 请
            case 0x8BA9: // 让
            case 0x6CA1: // 没
            case 0x8FD8: // 还
            case 0x7ED9: // 给
            case 0x5417: // 吗
            case 0x4E48: // 么
            case 0x620F: // 戏
            case 0x6863: // 档
            case 0x8BFB: // 读
            case 0x5F00: // 开
            case 0x5173: // 关
            case 0x8BA4: // 认
            case 0x4E70: // 买
            case 0x5356: // 卖
            case 0x5907: // 备
            case 0x6001: // 态
            case 0x7ECF: // 经
            case 0x9A8C: // 验
            case 0x51FB: // 击
            case 0x4F24: // 伤
            case 0x6218: // 战
            case 0x80DC: // 胜
            case 0x7EE7: // 继
            case 0x9009: // 选
            case 0x9879: // 项
            case 0x5355: // 单
            case 0x5E2E: // 帮
            case 0x9519: // 错
            case 0x8BEF: // 误
            case 0x8F7D: // 载
            case 0x5220: // 删
            case 0x7F16: // 编
            case 0x8F91: // 辑
            case 0x7EA7: // 级
            case 0x5E01: // 币
            case 0x8D27: // 货
            case 0x9986: // 馆
            case 0x52A1: // 务
            case 0x7EBF: // 线
            case 0x5267: // 剧
            case 0x8BDD: // 话
            case 0x654C: // 敌
            case 0x9970: // 饰
            case 0x5B9D: // 宝
            case 0x94A5: // 钥
            case 0x56FE: // 图
            case 0x533A: // 区
            case 0x9547: // 镇
            case 0x5E84: // 庄
            case 0x8FF9: // 迹
            case 0x89C9: // 觉
            case 0x91CC: // 里
            case 0x70B9: // 点
            case 0x65F6: // 时
            case 0x95F4: // 间
            case 0x540E: // 后
            case 0x6765: // 来
            case 0x8FC7: // 过
            case 0x5BF9: // 对
            case 0x4E8E: // 于
            case 0x7740: // 着
            case 0x4E86: // 了
            case 0x7684: // 的 (长句无假名时强中文特征)
                return true;
            default:
                return false;
        }
    }

    // 快速判断字符串是否已经是中文或无需进翻译管线（如纯数字、RPG 短缩写 HP/MP/LV、已译中文句子）
    bool should_skip_enqueue_utf8(const std::string& s) {
        if (s.empty()) return true;
        // 常见无需翻译的 RPG 短缩写
        if (s == "HP" || s == "MP" || s == "TP" || s == "SP" || s == "LV" || s == "Lv" ||
            s == "EXP" || s == "ATK" || s == "DEF" || s == "MAT" || s == "MDF" || s == "AGI" ||
            s == "LUK" || s == "G" || s == "OK" || s == "ON" || s == "OFF") {
            return true;
        }

        int kana_count = 0;
        int cjk_count = 0;
        int ascii_alpha_count = 0;
        int cn_only_count = 0;
        bool has_cn_punct = false;

        size_t i = 0;
        while (i < s.size()) {
            unsigned char b = (unsigned char)s[i];
            // 跳过 RPG Maker 控制符如 \h[0], \C[1], \N[1], \.
            if (b == '\\' && i + 1 < s.size()) {
                i += 2;
                while (i < s.size() && ((s[i] >= 'A' && s[i] <= 'Z') || (s[i] >= 'a' && s[i] <= 'z'))) ++i;
                if (i < s.size() && s[i] == '[') {
                    size_t rb = s.find(']', i);
                    if (rb != std::string::npos) i = rb + 1;
                }
                continue;
            }
            if (b < 0x80) {
                if ((b >= 'A' && b <= 'Z') || (b >= 'a' && b <= 'z')) ++ascii_alpha_count;
                ++i;
            } else if ((b & 0xE0) == 0xC0 && i + 1 < s.size()) {
                i += 2;
            } else if ((b & 0xF0) == 0xE0 && i + 2 < s.size()) {
                uint32_t cp = ((uint32_t)(b & 0x0F) << 12) |
                              ((uint32_t)((unsigned char)s[i + 1] & 0x3F) << 6) |
                              ((uint32_t)((unsigned char)s[i + 2] & 0x3F));
                if ((cp >= 0x3040 && cp <= 0x309F) || (cp >= 0x30A0 && cp <= 0x30FF) ||
                    (cp >= 0xFF66 && cp <= 0xFF9F)) {
                    ++kana_count;
                } else if ((cp >= 0x4E00 && cp <= 0x9FFF) || (cp >= 0x3400 && cp <= 0x4DBF)) {
                    ++cjk_count;
                    if (is_simplified_cn_only_cp(cp)) ++cn_only_count;
                } else if (cp == 0x201C || cp == 0x201D || cp == 0x2018 || cp == 0x2019) {
                    has_cn_punct = true;
                }
                i += 3;
            } else if ((b & 0xF8) == 0xF0 && i + 3 < s.size()) {
                i += 4;
            } else {
                ++i;
            }
        }

        if (kana_count == 0 && cjk_count == 0 && ascii_alpha_count == 0) return true;
        // 含假名则一定是日文，需要翻译
        if (kana_count > 0) return false;
        // 无假名且含简体中文专属字或中文引号，或长句纯汉字（>=6汉字且0假名），判定为已是中文，绝不占用管线！
        if (cjk_count > 0 && ascii_alpha_count == 0) {
            if (cn_only_count > 0 || has_cn_punct || cjk_count >= 6) {
                return true;
            }
        }
        return false;
    }

    bool lookup_or_queue_utf8(const std::string& orig, std::string& out_tr) {
        g_stat_calls.fetch_add(1, std::memory_order_relaxed);
        if (orig.empty()) return false;

        std::string norm = normalize_newlines(orig);

        std::lock_guard<std::mutex> lk(g_mtx);
        // 1. 已译中文值直接放行，零开销不入队
        if (g_translated_vals.find(orig) != g_translated_vals.end() ||
            g_translated_vals.find(norm) != g_translated_vals.end()) {
            return false;
        }

        // 2. 命中本地缓存直接返回，完全不占翻译管线
        auto it = g_cache.find(orig);
        if (it == g_cache.end() && norm != orig) {
            it = g_cache.find(norm);
        }
        if (it != g_cache.end() && !it->second.empty() && it->second != orig) {
            uint64_t h = g_stat_hits.fetch_add(1, std::memory_order_relaxed) + 1;
            out_tr = it->second;
            if (h <= 8) {
                hook_log("[HIT #" + std::to_string(h) + "] \"" + orig.substr(0, 60) + "\" -> \"" + out_tr.substr(0, 60) + "\"");
            }
            return true;
        }

        // 去掉首尾空白再查一次缓存（并还原首尾空白）
        size_t first = norm.find_first_not_of(" \t\r\n");
        if (first != std::string::npos) {
            size_t last = norm.find_last_not_of(" \t\r\n");
            if (first > 0 || last + 1 < norm.size()) {
                std::string core = norm.substr(first, last - first + 1);
                auto it2 = g_cache.find(core);
                if (it2 != g_cache.end() && !it2->second.empty()) {
                    g_stat_hits.fetch_add(1, std::memory_order_relaxed);
                    out_tr = norm.substr(0, first) + it2->second + norm.substr(last + 1);
                    return true;
                }
            }
        }

        // 3. 未命中缓存：如果是纯中文/无需翻译/已尝试原样返回，则绝不入队占用管线！
        if (g_skip_cache.find(norm) != g_skip_cache.end() || should_skip_enqueue_utf8(norm)) {
            return false;
        }

        // 4. 仅将真正未翻译的新画面文本插到队头，队列严格上限 40 条（旧画面自动淘汰防堆积）
        if (g_pending_set.find(norm) == g_pending_set.end()) {
            while (g_pending_q.size() >= 40) {
                std::string dropped = g_pending_q.back();
                g_pending_q.pop_back();
                g_pending_set.erase(dropped);
            }
            g_pending_q.push_front(norm);
            g_pending_set.insert(norm);
            g_stat_queued.fetch_add(1, std::memory_order_relaxed);
        }
        return false;
    }

    // ==================== RGSS1 / RGSS2 / RGSS3 Ruby VM Hook ====================
#ifdef _WIN64
    constexpr const char* SELF_DLL_NAME = "TCNativeHook64.dll";
#else
    constexpr const char* SELF_DLL_NAME = "TCNativeHook32.dll";
#endif

    // Ruby 1.8 / 1.9 兼容的高速原生桥接脚本：
    // 1. 修复中文字体显示（防 □□□）
    // 2. 通过 Win32API 零延迟直调已加载在进程中的 TC_TranslateUTF8
    // 3. 拦截 Game_Message#all_text、Game_Message#choices、Window_Base#draw_text_ex、
    //    Window_Command#add_command、Bitmap#draw_text、Bitmap#text_size
    static std::string build_ruby_hook_script() {
        std::string rb = R"RB(# encoding: utf-8
begin
  unless defined?($tc_next_hook_loaded)
    $tc_next_hook_loaded = true
    module TCNext
      API_TR = Win32API.new('__SELF_DLL__', 'TC_TranslateUTF8', 'ppi', 'i')
      API_LOG = Win32API.new('__SELF_DLL__', 'TC_LogFromRuby', 'p', 'i')
      API_VER = Win32API.new('__SELF_DLL__', 'TC_GetCacheVersion', '', 'i')
      API_SCENE = Win32API.new('__SELF_DLL__', 'TC_OnSceneChanged', '', 'i')
      API_POP_MOD = Win32API.new('__SELF_DLL__', 'TC_PopModCmd', 'pi', 'i')
      API_SEND_WS = Win32API.new('__SELF_DLL__', 'TC_SendWsJson', 'p', 'i')
      BUF_SIZE = 16384
      MOD_BUF_SIZE = 8192
      @buf = "\0" * BUF_SIZE
      @buf.force_encoding('ASCII-8BIT') if @buf.respond_to?(:force_encoding)
      @mod_buf = "\0" * MOD_BUF_SIZE
      @mod_buf.force_encoding('ASCII-8BIT') if @mod_buf.respond_to?(:force_encoding)
      @busy = false
      @last_ver = 0
      @last_scene_id = nil
      @frame_tick = 0
      @in_char_draw = false

      # ===== 修改器实时状态（主线程安全） =====
      @god_mode = false
      @one_hit_kill = false
      @through = false
      @no_encounter = false
      @speed_mult = 1.0
      @speed_acc = 0.0
      @move_speed = 0
      @in_mod_cmd = false
      @cached_mapinfos = nil
      @base_frame_rate = (defined?(Graphics) && Graphics.respond_to?(:frame_rate)) ? Graphics.frame_rate : 60
      @base_frame_rate = 60 if @base_frame_rate <= 0

      def self.god_mode?; @god_mode; end
      def self.one_hit_kill?; @one_hit_kill; end
      def self.through?; @through; end
      def self.no_encounter?; @no_encounter; end
      def self.speed_mult; @speed_mult; end
      def self.move_speed; @move_speed; end

      def self.should_skip_graphics_update?
        return false if @speed_mult <= 2.0 || @in_mod_cmd
        skip_ratio = @speed_mult / 2.0
        @speed_acc += 1.0
        if @speed_acc < skip_ratio
          return true
        end
        @speed_acc -= skip_ratio
        false
      end

      def self.to_json(obj)
        case obj
        when NilClass
          'null'
        when TrueClass
          'true'
        when FalseClass
          'false'
        when Integer
          obj.to_s
        when Float
          (obj.nan? || obj.infinite?) ? '0' : obj.to_s
        when String
          s = to_utf8(obj) || ''
          esc = s.gsub(/[\\"\r\n\t\x00-\x1f]/) do |c|
            case c
            when '\\' then '\\\\'
            when '"'  then '\"'
            when "\r" then '\r'
            when "\n" then '\n'
            when "\t" then '\t'
            else sprintf('\u%04x', c.respond_to?(:ord) ? c.ord : c[0])
            end
          end
          '"' + esc + '"'
        when Array
          '[' + obj.map { |x| to_json(x) }.join(',') + ']'
        when Hash
          '{' + obj.map { |k, v| to_json(k.to_s) + ':' + to_json(v) }.join(',') + '}'
        else
          to_json(obj.to_s)
        end
      end

      def self.send_ws_rpc(method, params)
        payload = '{"id":"rgss","method":' + to_json(method) + ',"params":' + to_json(params) + '}'
        API_SEND_WS.call(payload)
      rescue => e
        log("send_ws_rpc err: #{e.class}: #{e.message}")
      end

      def self.parse_mod_cmd(raw)
        return [nil, {}] unless raw.is_a?(String)
        m = raw.match(/"method"\s*:\s*"([^"]+)"/)
        return [nil, {}] unless m
        method = m[1]
        params = {}
        pm = raw.match(/"params"\s*:\s*\{([^}]*)\}/)
        if pm
          body = pm[1]
          body.scan(/"([^"]+)"\s*:\s*(?:"((?:\\.|[^"\\])*)"|(true|false|null|-?\d+(?:\.\d+)?))/) do |k, sv, pv|
            if !sv.nil?
              val = sv.gsub(/\\(["\\nrt])/) { |m| { '\"' => '"', '\\\\' => '\\', '\n' => "\n", '\r' => "\r", '\t' => "\t" }[m] || m }
              params[k] = val
            elsif pv == 'true'
              params[k] = true
            elsif pv == 'false'
              params[k] = false
            elsif pv == 'null'
              params[k] = nil
            elsif pv && pv.include?('.')
              params[k] = pv.to_f
            elsif pv
              params[k] = pv.to_i
            end
          end
        end
        [method, params]
      end

      def self.current_scene
        if defined?(SceneManager) && SceneManager.respond_to?(:scene)
          SceneManager.scene
        elsif defined?($scene)
          $scene
        else
          nil
        end
      end

      def self.in_battle?
        sc = current_scene
        defined?(Scene_Battle) && sc && sc.is_a?(Scene_Battle)
      end

      def self.load_mapinfos
        return $data_mapinfos if defined?($data_mapinfos) && $data_mapinfos.is_a?(Hash)
        return @cached_mapinfos if @cached_mapinfos
        ['Data/MapInfos.rvdata2', 'Data/MapInfos.rvdata', 'Data/MapInfos.rxdata'].each do |p|
          begin
            mi = load_data(p)
            if mi.is_a?(Hash)
              @cached_mapinfos = mi
              return mi
            end
          rescue
          end
        end
        {}
      end

      def self.collect_snapshot
        sc = current_scene
        scene_name = sc ? sc.class.name.to_s : 'Unknown'
        on_title = defined?(Scene_Title) && sc && sc.is_a?(Scene_Title)
        ready = !on_title && defined?($game_party) && !$game_party.nil? && defined?($game_actors) && !$game_actors.nil?
        gold = ready ? ($game_party.gold.to_i rescue 0) : 0

        actors = []
        if ready && $game_party.respond_to?(:members)
          $game_party.members.each do |a|
            next unless a
            aid = a.respond_to?(:id) ? a.id.to_i : 0
            mhp = a.respond_to?(:mhp) ? a.mhp.to_i : (a.respond_to?(:maxhp) ? a.maxhp.to_i : 0)
            mp = a.respond_to?(:mp) ? a.mp.to_i : (a.respond_to?(:sp) ? a.sp.to_i : 0)
            mmp = a.respond_to?(:mmp) ? a.mmp.to_i : (a.respond_to?(:maxmp) ? a.maxmp.to_i : (a.respond_to?(:maxsp) ? a.maxsp.to_i : 0))
            atk = a.respond_to?(:atk) ? a.atk.to_i : 0
            dfn = a.respond_to?(:def) ? a.def.to_i : (a.respond_to?(:pdef) ? a.pdef.to_i : 0)
            mat = a.respond_to?(:mat) ? a.mat.to_i : (a.respond_to?(:spi) ? a.spi.to_i : (a.respond_to?(:int) ? a.int.to_i : 0))
            mdf = a.respond_to?(:mdf) ? a.mdf.to_i : (a.respond_to?(:mdef) ? a.mdef.to_i : 0)
            agi = a.respond_to?(:agi) ? a.agi.to_i : 0
            luk = a.respond_to?(:luk) ? a.luk.to_i : 0
            actors << {
              'id' => aid,
              'name' => (a.name.to_s rescue ''),
              'level' => (a.level.to_i rescue 1),
              'exp' => (a.exp.to_i rescue 0),
              'hp' => (a.hp.to_i rescue 0),
              'mhp' => mhp,
              'mp' => mp,
              'mmp' => mmp,
              'atk' => atk,
              'def' => dfn,
              'mat' => mat,
              'mdf' => mdf,
              'agi' => agi,
              'luk' => luk
            }
          end
        end

        switches = []
        if defined?($data_system) && $data_system && $data_system.respond_to?(:switches) && $data_system.switches
          arr = $data_system.switches
          lim = arr.size < 1501 ? arr.size : 1501
          i = 1
          while i < lim
            nm = arr[i].to_s
            val = (defined?($game_switches) && $game_switches) ? ($game_switches[i] ? true : false) : false
            if !nm.empty? || val
              switches << { 'id' => i, 'name' => nm, 'value' => val }
            end
            i += 1
          end
        end

        variables = []
        if defined?($data_system) && $data_system && $data_system.respond_to?(:variables) && $data_system.variables
          arr = $data_system.variables
          lim = arr.size < 1501 ? arr.size : 1501
          j = 1
          while j < lim
            nm = arr[j].to_s
            val = (defined?($game_variables) && $game_variables) ? $game_variables[j] : 0
            val_num = val.is_a?(Numeric) ? val : 0
            if !nm.empty? || val_num != 0
              variables << { 'id' => j, 'name' => nm, 'value' => val_num }
            end
            j += 1
          end
        end

        items = []
        if defined?($data_items) && $data_items
          lim = $data_items.size < 1501 ? $data_items.size : 1501
          k = 1
          while k < lim
            it = $data_items[k]
            if it && it.respond_to?(:name) && !it.name.to_s.empty?
              cnt = (ready && $game_party.respond_to?(:item_number)) ? $game_party.item_number(it).to_i : 0
              items << { 'id' => k, 'name' => it.name.to_s, 'count' => cnt, 'kind' => 'item' }
            end
            k += 1
          end
        end

        weapons = []
        if defined?($data_weapons) && $data_weapons
          lim = $data_weapons.size < 1501 ? $data_weapons.size : 1501
          w = 1
          while w < lim
            wp = $data_weapons[w]
            if wp && wp.respond_to?(:name) && !wp.name.to_s.empty?
              cnt = (ready && $game_party.respond_to?(:item_number)) ? $game_party.item_number(wp).to_i : 0
              weapons << { 'id' => w, 'name' => wp.name.to_s, 'count' => cnt, 'kind' => 'weapon' }
            end
            w += 1
          end
        end

        armors = []
        if defined?($data_armors) && $data_armors
          lim = $data_armors.size < 1501 ? $data_armors.size : 1501
          ar = 1
          while ar < lim
            arm = $data_armors[ar]
            if arm && arm.respond_to?(:name) && !arm.name.to_s.empty?
              cnt = (ready && $game_party.respond_to?(:item_number)) ? $game_party.item_number(arm).to_i : 0
              armors << { 'id' => ar, 'name' => arm.name.to_s, 'count' => cnt, 'kind' => 'armor' }
            end
            ar += 1
          end
        end

        maps = []
        mi = load_mapinfos
        if mi.is_a?(Hash)
          mi.keys.sort.each do |mid|
            info = mi[mid]
            next unless info && info.respond_to?(:name)
            maps << { 'id' => mid.to_i, 'name' => info.name.to_s }
          end
        end

        cur_map = nil
        if ready && defined?($game_map) && $game_map && defined?($game_player) && $game_player
          mid = ($game_map.map_id.to_i rescue 0)
          if mid > 0
            mname = (mi.is_a?(Hash) && mi[mid] && mi[mid].respond_to?(:name)) ? mi[mid].name.to_s : ''
            cur_map = {
              'id' => mid,
              'name' => mname,
              'x' => ($game_player.x.to_i rescue 0),
              'y' => ($game_player.y.to_i rescue 0)
            }
          end
        end

        {
          'ready' => ready,
          'sceneName' => scene_name,
          'inBattle' => in_battle?,
          'gold' => gold,
          'actors' => actors,
          'switches' => switches,
          'variables' => variables,
          'items' => items,
          'weapons' => weapons,
          'armors' => armors,
          'maps' => maps,
          'currentMap' => cur_map,
          'states' => {
            'godMode' => @god_mode,
            'oneHitKill' => @one_hit_kill,
            'through' => @through,
            'noEncounter' => @no_encounter,
            'speed' => @speed_mult,
            'moveSpeed' => @move_speed > 0 ? @move_speed : 4
          }
        }
      end

      def self.exec_mod_cmd(method, params)
        sc = current_scene
        on_title = defined?(Scene_Title) && sc && sc.is_a?(Scene_Title)
        ready = !on_title && defined?($game_party) && !$game_party.nil?
        case method
        when 'mod.getSnapshot'
          send_ws_rpc('mod.snapshot', collect_snapshot)
        when 'mod.setGodMode'
          @god_mode = params['enabled'] ? true : false
          if @god_mode && ready && $game_party.respond_to?(:members)
            $game_party.members.each { |a| a.hp = a.mhp if a && a.respond_to?(:mhp) && a.respond_to?(:hp=) }
          end
          log("Mod godMode=#{@god_mode}")
        when 'mod.setOneHitKill'
          @one_hit_kill = params['enabled'] ? true : false
          log("Mod oneHitKill=#{@one_hit_kill}")
        when 'mod.setThrough'
          @through = params['enabled'] ? true : false
          if defined?($game_player) && $game_player && $game_player.respond_to?(:through=)
            $game_player.through = @through
          end
          log("Mod through=#{@through}")
        when 'mod.setNoEncounter'
          @no_encounter = params['enabled'] ? true : false
          log("Mod noEncounter=#{@no_encounter}")
        when 'mod.setSpeed'
          mult = (params['multiplier'] || 1).to_f
          mult = 1.0 if mult < 1.0
          mult = 8.0 if mult > 8.0
          @speed_mult = mult
          @speed_acc = 0.0
          if defined?(Graphics) && Graphics.respond_to?(:frame_rate=)
            target_fr = (@base_frame_rate * (mult > 2.0 ? 2.0 : mult)).to_i
            target_fr = 120 if target_fr > 120
            target_fr = @base_frame_rate if target_fr < @base_frame_rate
            Graphics.frame_rate = target_fr
          end
          log("Mod speed=#{@speed_mult} frame_rate=#{(Graphics.frame_rate rescue 0)}")
        when 'mod.setMoveSpeed'
          sp = (params['speed'] || 4).to_i
          sp = 3 if sp < 3
          sp = 7 if sp > 7
          @move_speed = sp
          if defined?($game_player) && $game_player && $game_player.respond_to?(:move_speed=)
            $game_player.move_speed = sp
          end
          log("Mod moveSpeed=#{@move_speed}")
        when 'mod.setGold'
          if ready
            val = (params['value'] || 0).to_i
            val = 0 if val < 0
            diff = val - $game_party.gold.to_i
            $game_party.gain_gold(diff) if $game_party.respond_to?(:gain_gold)
            send_ws_rpc('mod.snapshot', collect_snapshot)
          else
            send_ws_rpc('mod.notice', { 'kind' => 'warn', 'message' => '请先进入游戏或读取存档后再修改金币' })
          end
        when 'mod.recoverAll'
          if ready
            $game_party.members.each { |a| a.recover_all if a && a.respond_to?(:recover_all) }
            send_ws_rpc('mod.snapshot', collect_snapshot)
          else
            send_ws_rpc('mod.notice', { 'kind' => 'warn', 'message' => '请先进入游戏或读取存档后再恢复状态' })
          end
        when 'mod.battleWin'
          if in_battle?
            if defined?($game_troop) && $game_troop && $game_troop.respond_to?(:members)
              $game_troop.members.each do |e|
                next unless e
                e.hp = 0 if e.respond_to?(:hp=)
                if e.respond_to?(:death_state_id) && e.respond_to?(:add_state)
                  e.add_state(e.death_state_id)
                elsif e.respond_to?(:add_state)
                  e.add_state(1)
                end
              end
            end
            if defined?(BattleManager) && BattleManager.respond_to?(:process_victory)
              BattleManager.process_victory
            end
            log("Mod battleWin executed")
          else
            send_ws_rpc('mod.notice', { 'kind' => 'warn', 'message' => '当前不在战斗场景中' })
          end
        when 'mod.battleEscape'
          if in_battle?
            if defined?(BattleManager) && BattleManager.respond_to?(:process_abort)
              BattleManager.process_abort
            elsif defined?(SceneManager)
              SceneManager.return
            end
            log("Mod battleEscape executed")
          else
            send_ws_rpc('mod.notice', { 'kind' => 'warn', 'message' => '当前不在战斗场景中' })
          end
        when 'mod.openSave'
          if ready
            if defined?(SceneManager) && defined?(Scene_Save)
              SceneManager.call(Scene_Save) unless SceneManager.scene_is?(Scene_Save)
            elsif defined?(Scene_Save)
              $scene = Scene_Save.new
            elsif defined?(Scene_File)
              $scene = Scene_File.new(true, false, false)
            end
            log("Mod openSave executed")
          else
            send_ws_rpc('mod.notice', { 'kind' => 'warn', 'message' => '请先进入游戏读档后再打开存档界面' })
          end
        when 'mod.teleport'
          map_id = (params['mapId'] || 0).to_i
          tx = (params['x'] || 0).to_i
          ty = (params['y'] || 0).to_i
          if ready && defined?($game_player) && $game_player && map_id > 0
            if $game_player.respond_to?(:reserve_transfer)
              $game_player.reserve_transfer(map_id, tx, ty, 2)
              if defined?(SceneManager) && defined?(Scene_Map) && !SceneManager.scene_is?(Scene_Map)
                SceneManager.goto(Scene_Map)
              end
            elsif defined?($game_temp) && $game_temp.respond_to?(:player_transferring=)
              $game_temp.player_transferring = true
              $game_temp.player_new_map_id = map_id
              $game_temp.player_new_x = tx
              $game_temp.player_new_y = ty
            end
            log("Mod teleport map=#{map_id} (#{tx},#{ty})")
          else
            send_ws_rpc('mod.notice', { 'kind' => 'warn', 'message' => '请先进入地图并选择有效目标地图' })
          end
        when 'mod.setActorStat'
          if ready && defined?($game_actors) && $game_actors
            aid = (params['actorId'] || 1).to_i
            stat = params['stat'].to_s
            val = (params['value'] || 0).to_i
            actor = $game_actors[aid]
            if actor
              case stat
              when 'level'
                val = 1 if val < 1
                if actor.respond_to?(:change_level)
                  actor.change_level(val, false)
                elsif actor.respond_to?(:level=)
                  actor.level = val
                end
              when 'exp'
                val = 0 if val < 0
                if actor.respond_to?(:change_exp)
                  actor.change_exp(val, false)
                elsif actor.respond_to?(:exp=)
                  actor.exp = val
                end
              when 'hp'
                actor.hp = val if actor.respond_to?(:hp=)
              when 'mp'
                if actor.respond_to?(:mp=)
                  actor.mp = val
                elsif actor.respond_to?(:sp=)
                  actor.sp = val
                end
              when 'mhp', 'mmp', 'atk', 'def', 'mat', 'mdf', 'agi', 'luk'
                pmap = { 'mhp' => 0, 'mmp' => 1, 'atk' => 2, 'def' => 3, 'mat' => 4, 'mdf' => 5, 'agi' => 6, 'luk' => 7 }
                pid = pmap[stat]
                if pid && actor.respond_to?(:add_param) && actor.respond_to?(:param)
                  delta = val - actor.param(pid).to_i
                  actor.add_param(pid, delta)
                end
              when 'addAllParams'
                delta = val > 0 ? val : 100
                if actor.respond_to?(:add_param)
                  [2, 3, 4, 5, 6, 7].each { |pid| actor.add_param(pid, delta) }
                end
              end
              send_ws_rpc('mod.snapshot', collect_snapshot)
            end
          else
            send_ws_rpc('mod.notice', { 'kind' => 'warn', 'message' => '请先进入游戏或读取存档后再修改角色属性' })
          end
        when 'mod.setItem', 'mod.setWeapon', 'mod.setArmor'
          if ready
            iid = (params['itemId'] || 0).to_i
            cnt = (params['count'] || 0).to_i
            cnt = 0 if cnt < 0
            db = method == 'mod.setWeapon' ? (defined?($data_weapons) ? $data_weapons : nil) :
                 method == 'mod.setArmor' ? (defined?($data_armors) ? $data_armors : nil) :
                 (defined?($data_items) ? $data_items : nil)
            obj = db && iid > 0 ? db[iid] : nil
            if obj && $game_party.respond_to?(:gain_item) && $game_party.respond_to?(:item_number)
              diff = cnt - $game_party.item_number(obj).to_i
              $game_party.gain_item(obj, diff)
              send_ws_rpc('mod.snapshot', collect_snapshot)
            end
          else
            send_ws_rpc('mod.notice', { 'kind' => 'warn', 'message' => '请先进入游戏或读取存档后再修改物品' })
          end
        when 'mod.setSwitch'
          if defined?($game_switches) && $game_switches
            sid = (params['id'] || 0).to_i
            val = params['value'] ? true : false
            if sid > 0
              $game_switches[sid] = val
              $game_map.need_refresh = true if defined?($game_map) && $game_map && $game_map.respond_to?(:need_refresh=)
              send_ws_rpc('mod.snapshot', collect_snapshot)
            end
          else
            send_ws_rpc('mod.notice', { 'kind' => 'warn', 'message' => '请先进入游戏或读取存档后再修改开关' })
          end
        when 'mod.setVariable'
          if defined?($game_variables) && $game_variables
            vid = (params['id'] || 0).to_i
            val = (params['value'] || 0).to_i
            if vid > 0
              $game_variables[vid] = val
              $game_map.need_refresh = true if defined?($game_map) && $game_map && $game_map.respond_to?(:need_refresh=)
              send_ws_rpc('mod.snapshot', collect_snapshot)
            end
          else
            send_ws_rpc('mod.notice', { 'kind' => 'warn', 'message' => '请先进入游戏或读取存档后再修改变量' })
          end
        when 'mod.toggleAllSelfSwitch'
          if defined?($game_self_switches) && $game_self_switches && defined?($game_map) && $game_map && $game_map.respond_to?(:events)
            letter = (params['letter'] || 'A').to_s
            val = params['value'] ? true : false
            mid = $game_map.map_id
            $game_map.events.keys.each do |eid|
              $game_self_switches[[mid, eid, letter]] = val
            end
            $game_map.need_refresh = true if $game_map.respond_to?(:need_refresh=)
            log("Mod toggleAllSelfSwitch map=#{mid} #{letter}=#{val}")
          else
            send_ws_rpc('mod.notice', { 'kind' => 'warn', 'message' => '请先进入地图后再操作独立开关' })
          end
        end
      rescue => e
        log("ModCmd EXCEPTION (#{method}): #{e.class}: #{e.message}")
        send_ws_rpc('mod.notice', { 'kind' => 'error', 'message' => "修改器指令执行异常 (#{method}): #{e.message}" })
      end

      def self.poll_mod_cmds
        return if @in_mod_cmd
        @in_mod_cmd = true
        begin
          loops = 0
          while loops < 8
            n = API_POP_MOD.call(@mod_buf, MOD_BUF_SIZE)
            break if n <= 0
            raw = @mod_buf[0, n].dup
            raw.force_encoding('UTF-8') if raw.respond_to?(:force_encoding)
            method, params = parse_mod_cmd(raw)
            exec_mod_cmd(method, params) if method
            loops += 1
          end
        rescue => e
          log("poll_mod_cmds EXCEPTION: #{e.class}: #{e.message}")
        ensure
          @in_mod_cmd = false
        end
      end

      def self.in_char_draw=(v)
        @in_char_draw = v
      end

      def self.in_char_draw?
        @in_char_draw
      end

      def self.check_redraw
        # 切换场景时立刻通知底层淘汰旧场景积压，优先翻译当前新画面（保留最多 2 条防上下文断层）
        if defined?(SceneManager) && SceneManager.respond_to?(:scene) && SceneManager.scene
          sid = SceneManager.scene.object_id
          if @last_scene_id && @last_scene_id != sid
            API_SCENE.call
          end
          @last_scene_id = sid
        end
        @frame_tick += 1
        return if (@frame_tick % 3) != 0
        v = API_VER.call
        return if v == @last_ver || v <= 1
        @last_ver = v
        refresh_scene_windows
      rescue
      end

      def self.last_msg_orig=(s)
        @last_msg_orig = s
        @last_msg_swapped = false
      end

      def self.refresh_scene_windows
        return unless defined?(SceneManager) && SceneManager.respond_to?(:scene) && SceneManager.scene
        sc = SceneManager.scene
        sc.instance_variables.each do |iv|
          w = sc.instance_variable_get(iv)
          next unless w && defined?(Window) && w.is_a?(Window)
          next if w.respond_to?(:disposed?) && w.disposed?
          if defined?(Window_Message) && w.is_a?(Window_Message)
            # 当对话框已打开并等待玩家按键时，译文一到立刻就地重绘为中文（无需翻页再回来）
            begin
              if !@last_msg_swapped && @last_msg_orig && !@last_msg_orig.empty? &&
                 w.respond_to?(:open?) && w.open? && w.respond_to?(:pause) && w.pause &&
                 w.respond_to?(:contents) && w.contents && w.respond_to?(:draw_text_ex)
                s = to_utf8(@last_msg_orig)
                hit = s ? tr_one(s) : nil
                if hit && hit != s
                  nx = w.respond_to?(:new_line_x) ? w.new_line_x : 0
                  w.contents.clear
                  w.reset_font_settings if w.respond_to?(:reset_font_settings)
                  w.draw_face($game_message.face_name, $game_message.face_index, 0, 0) if w.respond_to?(:draw_face) && defined?($game_message) && $game_message && !$game_message.face_name.to_s.empty?
                  w.draw_text_ex(nx, 0, hit)
                  w.pause = true
                  @last_msg_swapped = true
                end
              end
            rescue
            end
            next
          end
          begin
            if defined?(Window_Command) && w.is_a?(Window_Command)
              w.clear_command_list if w.respond_to?(:clear_command_list)
              w.make_command_list if w.respond_to?(:make_command_list)
              w.refresh if w.respond_to?(:refresh)
            elsif defined?(Window_Help) && w.is_a?(Window_Help)
              txt = w.instance_variable_get(:@text)
              if txt.is_a?(String) && !txt.empty?
                w.set_text(txt)
              elsif w.respond_to?(:refresh)
                w.refresh
              end
            elsif w.respond_to?(:refresh)
              w.refresh
            end
          rescue
          end
        end
      end

      def self.log(msg)
        begin
          API_LOG.call(msg.to_s)
        rescue
        end
      end

      def self.to_utf8(str)
        return nil unless str.is_a?(String)
        return nil if str.empty?
        if str.respond_to?(:encoding)
          s = str.dup
          enc_name = s.encoding.name
          if enc_name == 'ASCII-8BIT' || enc_name == 'US-ASCII'
            s.force_encoding('UTF-8')
            s = s.encode('UTF-8', 'Shift_JIS', :invalid => :replace, :undef => :replace) unless s.valid_encoding?
          elsif enc_name != 'UTF-8'
            s = s.encode('UTF-8', :invalid => :replace, :undef => :replace)
          elsif !s.valid_encoding?
            s = s.encode('UTF-8', :invalid => :replace, :undef => :replace)
          end
          s
        else
          str
        end
      end

      def self.tr_one(s)
        n = API_TR.call(s, @buf, BUF_SIZE)
        if n > 0 && n < BUF_SIZE
          out = @buf[0, n].dup
          out.force_encoding('UTF-8') if out.respond_to?(:force_encoding)
          return out
        end
        nil
      end

      def self.tr(str, skip_single_char = false)
        return str if @busy || !str.is_a?(String) || str.empty?
        return str if skip_single_char && str.length <= 1
        @busy = true
        begin
          s = to_utf8(str)
          return str unless s
          hit = tr_one(s)
          return hit if hit
          if s.include?("\n")
            changed = false
            lines = s.split("\n", -1).map do |line|
              if line.empty?
                line
              else
                lh = tr_one(line)
                if lh
                  changed = true
                  lh
                else
                  line
                end
              end
            end
            return lines.join("\n") if changed
          end
          str
        rescue => e
          unless @err_logged
            @err_logged = true
            log("TCNext.tr EXCEPTION: #{e.class}: #{e.message}")
          end
          str
        ensure
          @busy = false
        end
      end
    end

    # 1) 中文字体兜底，避免日语默认字体显示方框
    if defined?(Font)
      begin
        cn_fonts = ['Microsoft YaHei', 'SimHei', 'NSimSun']
        cur = Font.default_name
        Font.default_name = cur.is_a?(Array) ? (cn_fonts + cur).uniq : (cn_fonts + [cur.to_s]).uniq
      rescue
      end
    end

    hooked = []

    # 2) 对话整段翻译（精确命中扫描导出的多行 \n 对话缓存，且完整保留 \h[0]、\C[1]、\. 等控制符）
    if defined?(Game_Message)
      class ::Game_Message
        if method_defined?(:all_text) && !method_defined?(:tc_orig_all_text)
          alias tc_orig_all_text all_text
          def all_text
            orig = tc_orig_all_text
            res = TCNext.tr(orig, false)
            TCNext.last_msg_orig = (res == orig ? orig : nil)
            res
          end
        end
        if method_defined?(:choices) && !method_defined?(:tc_orig_choices)
          alias tc_orig_choices choices
          def choices
            arr = tc_orig_choices
            return arr unless arr.is_a?(Array)
            arr.map { |c| c.is_a?(String) ? TCNext.tr(c, false) : c }
          end
        end
      end
      hooked << 'Game_Message'
    end

    # 3) 帮助栏 / 物品说明 / 战斗日志 / 自定义对话框脚本兜底
    if defined?(Window_Base)
      class ::Window_Base
        if method_defined?(:draw_text_ex) && !method_defined?(:tc_orig_draw_text_ex)
          alias tc_orig_draw_text_ex draw_text_ex
          def draw_text_ex(x, y, text)
            tc_orig_draw_text_ex(x, y, TCNext.tr(text, false))
          end
        end
        if method_defined?(:convert_escape_characters) && !method_defined?(:tc_orig_convert_escape_characters)
          alias tc_orig_convert_escape_characters convert_escape_characters
          def convert_escape_characters(text)
            tc_orig_convert_escape_characters(TCNext.tr(text, false))
          end
        end
        if method_defined?(:process_normal_character) && !method_defined?(:tc_orig_process_normal_character)
          alias tc_orig_process_normal_character process_normal_character
          def process_normal_character(c, pos)
            prev = TCNext.in_char_draw?
            TCNext.in_char_draw = true
            begin
              tc_orig_process_normal_character(c, pos)
            ensure
              TCNext.in_char_draw = prev
            end
          end
        end
      end
      hooked << 'Window_Base'
    end

    if defined?(Window_Help)
      class ::Window_Help
        if method_defined?(:set_text) && !method_defined?(:tc_orig_set_text)
          alias tc_orig_set_text set_text
          def set_text(text)
            tc_orig_set_text(text.is_a?(String) ? TCNext.tr(text, false) : text)
          end
        end
      end
      hooked << 'Window_Help'
    end

    if defined?(Window_BattleLog)
      class ::Window_BattleLog
        if method_defined?(:add_text) && !method_defined?(:tc_orig_add_text)
          alias tc_orig_add_text add_text
          def add_text(text)
            tc_orig_add_text(text.is_a?(String) ? TCNext.tr(text, false) : text)
          end
        end
      end
      hooked << 'Window_BattleLog'
    end

    # 4) 标题 / 菜单 / 商店指令列表
    if defined?(Window_Command)
      class ::Window_Command
        if method_defined?(:add_command) && !method_defined?(:tc_orig_add_command)
          alias tc_orig_add_command add_command
          def add_command(name, symbol, enabled = true, ext = nil)
            tc_orig_add_command(TCNext.tr(name, false), symbol, enabled, ext)
          end
        end
      end
      hooked << 'Window_Command'
    end

    # 5) 通用 Bitmap 文字绘制 & 宽度计算（仅在逐字打字机时跳过单字，保留菜单单字汉字如 金/力/毒/炎）
    if defined?(Bitmap)
      class ::Bitmap
        if method_defined?(:draw_text) && !method_defined?(:tc_orig_draw_text)
          alias tc_orig_draw_text draw_text
          def draw_text(*args)
            skip1 = TCNext.in_char_draw?
            if args.size >= 5 && args[4].is_a?(String)
              args[4] = TCNext.tr(args[4], skip1)
            elsif args.size >= 2 && args[1].is_a?(String)
              args[1] = TCNext.tr(args[1], skip1)
            end
            tc_orig_draw_text(*args)
          end
        end
        if method_defined?(:text_size) && !method_defined?(:tc_orig_text_size)
          alias tc_orig_text_size text_size
          def text_size(str)
            tc_orig_text_size(str.is_a?(String) ? TCNext.tr(str, TCNext.in_char_draw?) : str)
          end
        end
      end
      hooked << 'Bitmap'
    end

    # 6) 修改器战斗/探索底层 Hook（无敌、一击必杀、穿墙、免遇敌、移速）
    if defined?(Game_BattlerBase)
      class ::Game_BattlerBase
        if method_defined?(:hp=) && !method_defined?(:tc_orig_hp_eq)
          alias tc_orig_hp_eq hp=
          def hp=(hp)
            if TCNext.god_mode? && defined?(Game_Actor) && self.is_a?(Game_Actor)
              mh = self.respond_to?(:mhp) ? self.mhp : hp
              hp = mh if hp < mh
            elsif TCNext.one_hit_kill? && defined?(Game_Enemy) && self.is_a?(Game_Enemy)
              hp = 0 if @hp && hp < @hp
            end
            tc_orig_hp_eq(hp)
          end
        end
      end
      hooked << 'Game_BattlerBase(Mod)'
    elsif defined?(Game_Battler)
      class ::Game_Battler
        if method_defined?(:hp=) && !method_defined?(:tc_orig_hp_eq)
          alias tc_orig_hp_eq hp=
          def hp=(hp)
            if TCNext.god_mode? && defined?(Game_Actor) && self.is_a?(Game_Actor)
              mh = self.respond_to?(:maxhp) ? self.maxhp : hp
              hp = mh if hp < mh
            elsif TCNext.one_hit_kill? && defined?(Game_Enemy) && self.is_a?(Game_Enemy)
              hp = 0 if @hp && hp < @hp
            end
            tc_orig_hp_eq(hp)
          end
        end
      end
      hooked << 'Game_Battler(Mod)'
    end

    if defined?(Game_Battler)
      class ::Game_Battler
        if method_defined?(:add_state) && !method_defined?(:tc_orig_add_state)
          alias tc_orig_add_state add_state
          def add_state(state_id)
            if TCNext.god_mode? && defined?(Game_Actor) && self.is_a?(Game_Actor)
              death_id = self.respond_to?(:death_state_id) ? self.death_state_id : 1
              return if state_id == death_id
            end
            tc_orig_add_state(state_id)
          end
        end
      end
    end

    if defined?(Game_Player)
      class ::Game_Player
        if method_defined?(:debug_through?) && !method_defined?(:tc_orig_debug_through?)
          alias tc_orig_debug_through? debug_through?
          def debug_through?
            return true if TCNext.through?
            tc_orig_debug_through?
          end
        elsif method_defined?(:passable?) && !method_defined?(:tc_orig_passable?)
          alias tc_orig_passable? passable?
          def passable?(x, y, d)
            return true if TCNext.through?
            tc_orig_passable?(x, y, d)
          end
        end
        if method_defined?(:update_encounter) && !method_defined?(:tc_orig_update_encounter)
          alias tc_orig_update_encounter update_encounter
          def update_encounter
            return if TCNext.no_encounter?
            tc_orig_update_encounter
          end
        end
        if method_defined?(:real_move_speed) && !method_defined?(:tc_orig_real_move_speed)
          alias tc_orig_real_move_speed real_move_speed
          def real_move_speed
            if TCNext.move_speed > 0
              sp = TCNext.move_speed + (self.respond_to?(:dash?) && self.dash? ? 1 : 0)
              return sp > 7 ? 7 : sp
            end
            tc_orig_real_move_speed
          end
        end
      end
      hooked << 'Game_Player(Mod)'
    end

    # 7) Graphics.update 轻量监听缓存版本号变化、执行主线程修改器指令与高倍速调度
    if defined?(Graphics) && Graphics.respond_to?(:update)
      class << Graphics
        unless method_defined?(:tc_orig_update)
          alias tc_orig_update update
          def update
            TCNext.poll_mod_cmds
            TCNext.check_redraw
            return if TCNext.should_skip_graphics_update?
            tc_orig_update
          end
        end
      end
      hooked << 'Graphics'
    end

    TCNext.log("Ruby hook installed OK: " + hooked.join(", ") + " | Font=" + (defined?(Font) ? Font.default_name.inspect : "N/A"))
    # 若注入时已在标题界面，自动刷新命令窗口使标题选项立即变成译文
    if defined?(SceneManager) && SceneManager.respond_to?(:scene) && SceneManager.scene
      begin
        sc = SceneManager.scene
        TCNext.log("Current scene=" + sc.class.name)
        cw = sc.instance_variable_get(:@command_window)
        if cw && cw.respond_to?(:refresh)
          cw.clear_command_list if cw.respond_to?(:clear_command_list)
          cw.make_command_list if cw.respond_to?(:make_command_list)
          cw.refresh
          TCNext.log("Refreshed current scene @command_window")
        end
      rescue => se
        TCNext.log("Scene inspect/refresh err: #{se.class}: #{se.message}")
      end
    end
  end
rescue => ex
  begin
    Win32API.new('__SELF_DLL__', 'TC_LogFromRuby', 'p', 'i').call("Ruby hook EXCEPTION: #{ex.class}: #{ex.message}")
  rescue
  end
end
)RB";
        size_t p = 0;
        while ((p = rb.find("__SELF_DLL__", p)) != std::string::npos) {
            rb.replace(p, 12, SELF_DLL_NAME);
            p += strlen(SELF_DLL_NAME);
        }
        return rb;
    }

    LRESULT CALLBACK Hook_GameWndProc(HWND hwnd, UINT msg, WPARAM wParam, LPARAM lParam) {
        if (msg == WM_TC_INJECT_RUBY) {
            if (!g_ruby_injected.exchange(true) && g_rgss_eval) {
                std::string script = build_ruby_hook_script();
                hook_log("MainThread WM_TC_INJECT_RUBY calling RGSSEval(len=" + std::to_string(script.size()) + ")");
                int rc = g_rgss_eval(script.c_str());
                std::string errText;
                if (rc != 0 && g_rgss_err_msg) {
                    const char* em = g_rgss_err_msg();
                    if (em) errText = em;
                }
                hook_log("RGSSEval returned rc=" + std::to_string(rc) +
                         (errText.empty() ? "" : (" err=" + errText)));
            }
            return 0;
        }
        return g_orig_wndproc ? CallWindowProcW(g_orig_wndproc, hwnd, msg, wParam, lParam)
                              : DefWindowProcW(hwnd, msg, wParam, lParam);
    }

    struct EnumWndCtx {
        DWORD pid;
        HWND best_rgss;
        HWND best_any;
    };

    BOOL CALLBACK EnumWindowsForPidProc(HWND hwnd, LPARAM lParam) {
        auto* ctx = reinterpret_cast<EnumWndCtx*>(lParam);
        DWORD wpid = 0;
        GetWindowThreadProcessId(hwnd, &wpid);
        if (wpid != ctx->pid) return TRUE;
        wchar_t cls[128] = {0};
        GetClassNameW(hwnd, cls, 127);
        if (wcsstr(cls, L"RGSS") != nullptr) {
            ctx->best_rgss = hwnd;
            return FALSE;
        }
        if (IsWindowVisible(hwnd) && ctx->best_any == nullptr) {
            ctx->best_any = hwnd;
        }
        return TRUE;
    }

    HWND find_game_window() {
        EnumWndCtx ctx{GetCurrentProcessId(), nullptr, nullptr};
        EnumWindows(EnumWindowsForPidProc, reinterpret_cast<LPARAM>(&ctx));
        return ctx.best_rgss ? ctx.best_rgss : ctx.best_any;
    }

    bool find_rgss_module(HMODULE& outMod, std::string& outName) {
        HANDLE snap = CreateToolhelp32Snapshot(TH32CS_SNAPMODULE, GetCurrentProcessId());
        if (snap == INVALID_HANDLE_VALUE) return false;
        MODULEENTRY32W me{};
        me.dwSize = sizeof(me);
        bool found = false;
        if (Module32FirstW(snap, &me)) {
            do {
                std::string mname = wide_to_utf8(me.szModule, (int)wcslen(me.szModule));
                std::string low = mname;
                for (char& c : low) if (c >= 'A' && c <= 'Z') c = (char)(c - 'A' + 'a');
                if (low.rfind("rgss", 0) == 0 && low.find(".dll") != std::string::npos) {
                    if (GetProcAddress(me.hModule, "RGSSEval") != nullptr) {
                        outMod = me.hModule;
                        outName = mname;
                        found = true;
                        break;
                    }
                }
            } while (Module32NextW(snap, &me));
        }
        CloseHandle(snap);
        return found;
    }

    // ==================== 非 RGSS 原生引擎安全边界校验 GDI IAT Hook ====================
    using FnTextOutW = BOOL(WINAPI*)(HDC, int, int, LPCWSTR, int);
    using FnExtTextOutW = BOOL(WINAPI*)(HDC, int, int, UINT, const RECT*, LPCWSTR, UINT, const INT*);
    using FnDrawTextW = int(WINAPI*)(HDC, LPCWSTR, int, LPRECT, UINT);
    using FnTextOutA = BOOL(WINAPI*)(HDC, int, int, LPCSTR, int);
    using FnDrawTextA = int(WINAPI*)(HDC, LPCSTR, int, LPRECT, UINT);
    using FnGetTextExtentPoint32W = BOOL(WINAPI*)(HDC, LPCWSTR, int, LPSIZE);
    using FnCreateFontW = HFONT(WINAPI*)(int, int, int, int, int, DWORD, DWORD, DWORD, DWORD, DWORD, DWORD, DWORD, DWORD, LPCWSTR);
    using FnMultiByteToWideChar = int(WINAPI*)(UINT, DWORD, LPCCH, int, LPWSTR, int);
    using FnCreateFileA = HANDLE(WINAPI*)(LPCSTR, DWORD, DWORD, LPSECURITY_ATTRIBUTES, DWORD, DWORD, HANDLE);
    using FnCreateFileW = HANDLE(WINAPI*)(LPCWSTR, DWORD, DWORD, LPSECURITY_ATTRIBUTES, DWORD, DWORD, HANDLE);
    using FnTimeGetTime = DWORD(WINAPI*)();
    using FnQueryPerformanceCounter = BOOL(WINAPI*)(LARGE_INTEGER*);

    FnTextOutW g_origTextOutW = nullptr;
    FnExtTextOutW g_origExtTextOutW = nullptr;
    FnDrawTextW g_origDrawTextW = nullptr;
    FnTextOutA g_origTextOutA = nullptr;
    FnDrawTextA g_origDrawTextA = nullptr;
    FnGetTextExtentPoint32W g_origGetTextExtentPoint32W = nullptr;
    FnCreateFontW g_origCreateFontW = nullptr;
    FnMultiByteToWideChar g_origMultiByteToWideChar = nullptr;
    FnCreateFileA g_origCreateFileA = nullptr;
    FnCreateFileW g_origCreateFileW = nullptr;
    FnTimeGetTime g_origTimeGetTime = nullptr;
    FnQueryPerformanceCounter g_origQueryPerformanceCounter = nullptr;

    thread_local bool tl_in_mbtw = false;
    thread_local bool tl_in_createfile = false;
    thread_local bool tl_in_dxconv = false;

    bool is_ptr_readable(const void* ptr, size_t len);
    bool looks_like_filepath_ansi(const char* s, size_t len);
    bool has_non_ascii_bytes(const char* s, size_t len);
    bool wolf_decode_mixed_path_to_wide(const char* s, size_t len, std::wstring& outW);

#ifndef _WIN64
    // ==================== Wolf RPG (x86) 轻量级 Inline Trampoline Hook ====================
    // 专门用于挂钩 DxLib::ConvString（前 10 字节为 sub esp, 8/12 + cmp dword ptr [imm32], 0，无任何相对跳转）
    using FnDxConvString5 = int(__cdecl*)(const char* input, int inputFmt, char* output, size_t outputBytes, int outputFmt);
    using FnDxConvString6 = int(__cdecl*)(const char* input, int inputBytes, int inputFmt, char* output, int outputBytes, int outputFmt);

    FnDxConvString5 g_origDxConvString5 = nullptr;
    FnDxConvString6 g_origDxConvString6 = nullptr;
    std::atomic<uint64_t> g_wolf_conv_calls{0};

    void* find_pattern_in_module(HMODULE mod, const uint8_t* pat, const uint8_t* mask, size_t len) {
        if (!mod || !is_ptr_readable(mod, sizeof(IMAGE_DOS_HEADER))) return nullptr;
        auto base = (uintptr_t)mod;
        auto dos = (PIMAGE_DOS_HEADER)base;
        if (dos->e_magic != IMAGE_DOS_SIGNATURE || dos->e_lfanew <= 0 || dos->e_lfanew > 0x10000) return nullptr;
        auto nt = (PIMAGE_NT_HEADERS)(base + dos->e_lfanew);
        if (!is_ptr_readable(nt, sizeof(IMAGE_NT_HEADERS)) || nt->Signature != IMAGE_NT_SIGNATURE) return nullptr;

        auto sec = IMAGE_FIRST_SECTION(nt);
        for (WORD s = 0; s < nt->FileHeader.NumberOfSections; ++s) {
            if (!(sec[s].Characteristics & IMAGE_SCN_MEM_EXECUTE)) continue;
            size_t sz = sec[s].Misc.VirtualSize ? sec[s].Misc.VirtualSize : sec[s].SizeOfRawData;
            if (sz < len) continue;
            const uint8_t* start = (const uint8_t*)(base + sec[s].VirtualAddress);
            if (!is_ptr_readable(start, sz)) continue;
            size_t end = sz - len;
            for (size_t i = 0; i <= end; ++i) {
                if (mask[0] && start[i] != pat[0]) continue;
                bool ok = true;
                for (size_t k = 1; k < len; ++k) {
                    if (mask[k] && start[i + k] != pat[k]) {
                        ok = false;
                        break;
                    }
                }
                if (ok) return (void*)(start + i);
            }
        }
        return nullptr;
    }

    // 安装 10 字节无相对寻址序言的 x86 5 字节 E9 Trampoline
    void* install_x86_trampoline_10(void* target, void* detour) {
        if (!target || !detour) return nullptr;
        uint8_t* tramp = (uint8_t*)VirtualAlloc(nullptr, 32, MEM_COMMIT | MEM_RESERVE, PAGE_EXECUTE_READWRITE);
        if (!tramp) return nullptr;
        memcpy(tramp, target, 10);
        tramp[10] = 0xE9;
        int32_t backRel = (int32_t)(((uintptr_t)target + 10) - ((uintptr_t)tramp + 15));
        memcpy(tramp + 11, &backRel, 4);
        FlushInstructionCache(GetCurrentProcess(), tramp, 15);

        DWORD oldProt = 0;
        if (!VirtualProtect(target, 10, PAGE_EXECUTE_READWRITE, &oldProt)) {
            VirtualFree(tramp, 0, MEM_RELEASE);
            return nullptr;
        }
        uint8_t patch[10];
        patch[0] = 0xE9;
        int32_t toDetour = (int32_t)((uintptr_t)detour - ((uintptr_t)target + 5));
        memcpy(patch + 1, &toDetour, 4);
        for (int i = 5; i < 10; ++i) patch[i] = 0x90; // NOP padding
        memcpy(target, patch, 10);
        FlushInstructionCache(GetCurrentProcess(), target, 10);
        VirtualProtect(target, 10, oldProt, &oldProt);
        return tramp;
    }

    bool is_dxlib_boot_diag_utf8(const std::string& s) {
        static const char* kNoise[] = {
            "D3DFMT_", "Direct3D", "DirectInput", "DirectSound", "DirectDraw",
            "\xE3\x82\xB7\xE3\x82\xA7\xE3\x83\xBC\xE3\x83\x80\xE3\x83\xBC", // シェーダー
            "\xE3\x83\x86\xE3\x82\xAF\xE3\x82\xB9\xE3\x83\x81\xE3\x83\xA3", // テクスチャ
            "\xE3\x83\x90\xE3\x83\x83\xE3\x83\x95\xE3\x82\xA1\xE3\x83\x95\xE3\x82\xA9\xE3\x83\xBC\xE3\x83\x9E\xE3\x83\x83\xE3\x83\x88", // バッファフォーマット
            "\xE3\x82\xAB\xE3\x83\xA9\xE3\x83\xBC\xE3\x83\x95\xE3\x82\xA9\xE3\x83\xBC\xE3\x83\x9E\xE3\x83\x83\xE3\x83\x88", // カラーフォーマット
            "\xE3\x83\x97\xE3\x83\xAA\xE3\x83\x9F\xE3\x83\x86\xE3\x82\xA3\xE3\x83\x96", // プリミティブ
            "\xE9\xA0\x82\xE7\x82\xB9\xE3\x82\xA4\xE3\x83\xB3\xE3\x83\x87\xE3\x83\x83\xE3\x82\xAF\xE3\x82\xB9", // 頂点インデックス
            "\xE3\x83\xAC\xE3\x83\xB3\xE3\x83\x80\xE3\x83\xAA\xE3\x83\xB3\xE3\x82\xB0", // レンダリング
            "\xE6\xB8\x9B\xE7\xAE\x97\xE5\x90\x88\xE6\x88\x90", // 減算合成
            "\xE3\x83\x95\xE3\x82\xA9\xE3\x83\xBC\xE3\x83\x9E\xE3\x83\x83\xE3\x83\x88\xE3\x81\xAF", // フォーマットは
            "\xE3\x82\xB4\xE3\x82\xB7\xE3\x83\x83\xE3\x82\xAF", // ゴシック (字体名)
            "\xE6\x98\x8E\xE6\x9C\x9D", // 明朝 (字体名)
            "\xE3\x83\xA1\xE3\x82\xA4\xE3\x83\xAA\xE3\x82\xAA", // メイリオ (字体名)
            "\xE3\x81\x97\xE3\x81\xAD\xE3\x81\x8D\xE3\x82\x83\xE3\x81\xB7\xE3\x81\x97\xE3\x82\x87\xE3\x82\x93", // しねきゃぷしょん (字体名)
        };
        for (const char* pat : kNoise) {
            if (s.find(pat) != std::string::npos) return true;
        }
        return false;
    }

    bool wolf_try_translate_sjis(const char* input, int inputBytes, std::string& outTrUtf8) {
        if (!input || !g_origMultiByteToWideChar) return false;
        size_t srcLen = (inputBytes < 0) ? strnlen(input, 4096) : (size_t)inputBytes;
        if (srcLen < 2 || srcLen >= 4096) return false;
        if (!has_non_ascii_bytes(input, srcLen)) return false;
        if (looks_like_filepath_ansi(input, srcLen)) return false;

        int wlen = g_origMultiByteToWideChar(932, 0, input, (int)srcLen, nullptr, 0);
        // 单个字符（如逐字绘制的 "体"/"験"/"版"）不送入大模型翻译队列，但外层仍会按 CP932 正确解码防乱码
        if (wlen < 2 || wlen >= 4096) return false;
        std::wstring wsrc((size_t)wlen, L'\0');
        g_origMultiByteToWideChar(932, 0, input, (int)srcLen, &wsrc[0], wlen);
        std::string utf8 = wide_to_utf8(wsrc.c_str(), wlen);
        if (utf8.empty() || is_dxlib_boot_diag_utf8(utf8)) return false;

        uint64_t cc = g_wolf_conv_calls.fetch_add(1, std::memory_order_relaxed) + 1;
        if (cc <= 12) {
            hook_log("[WOLF_CONV #" + std::to_string(cc) + "] \"" + utf8.substr(0, 80) + "\"");
        }
        return lookup_or_queue_utf8(utf8, outTrUtf8) && !outTrUtf8.empty();
    }

    int __cdecl Hook_DxConvString5(const char* input, int inputFmt, char* output, size_t outputBytes, int outputFmt) {
        if (!g_origDxConvString5) return -1;
        if (!tl_in_dxconv && input &&
            (inputFmt == 932 || inputFmt == 936 || inputFmt == 0 || inputFmt == 1) &&
            (outputFmt == 1200 || outputFmt == 65001 || outputFmt == 12000 || outputFmt == 12001)) {
            tl_in_dxconv = true;
            size_t srcLen = strnlen(input, 4096);
            if (srcLen > 0 && srcLen < 4096 && has_non_ascii_bytes(input, srcLen)) {
                if (looks_like_filepath_ansi(input, srcLen)) {
                    std::wstring fixedW;
                    int rc;
                    if (wolf_decode_mixed_path_to_wide(input, srcLen, fixedW)) {
                        std::string fixedUtf8 = wide_to_utf8(fixedW.c_str(), (int)fixedW.size());
                        rc = g_origDxConvString5(fixedUtf8.c_str(), 65001, output, outputBytes, outputFmt);
                    } else {
                        rc = g_origDxConvString5(input, inputFmt, output, outputBytes, outputFmt);
                    }
                    tl_in_dxconv = false;
                    return rc;
                }
                std::string tr;
                bool hit = wolf_try_translate_sjis(input, (int)srcLen, tr);
                int effInFmt = hit ? 65001 : (inputFmt == 936 ? 932 : inputFmt);
                int rc = hit ? g_origDxConvString5(tr.c_str(), 65001, output, outputBytes, outputFmt)
                             : g_origDxConvString5(input, effInFmt, output, outputBytes, outputFmt);
                tl_in_dxconv = false;
                return rc;
            }
            tl_in_dxconv = false;
        }
        return g_origDxConvString5(input, inputFmt, output, outputBytes, outputFmt);
    }

    int __cdecl Hook_DxConvString6(const char* input, int inputBytes, int inputFmt, char* output, int outputBytes, int outputFmt) {
        if (!g_origDxConvString6) return -1;
        if (!tl_in_dxconv && input &&
            (inputFmt == 932 || inputFmt == 936 || inputFmt == 0 || inputFmt == 1) &&
            (outputFmt == 1200 || outputFmt == 65001 || outputFmt == 12000 || outputFmt == 12001)) {
            tl_in_dxconv = true;
            size_t srcLen = (inputBytes < 0) ? strnlen(input, 4096) : (size_t)inputBytes;
            if (srcLen > 0 && srcLen < 4096 && has_non_ascii_bytes(input, srcLen)) {
                if (looks_like_filepath_ansi(input, srcLen)) {
                    std::wstring fixedW;
                    int rc;
                    if (wolf_decode_mixed_path_to_wide(input, srcLen, fixedW)) {
                        std::string fixedUtf8 = wide_to_utf8(fixedW.c_str(), (int)fixedW.size());
                        rc = g_origDxConvString6(fixedUtf8.c_str(), (int)fixedUtf8.size(), 65001, output, outputBytes, outputFmt);
                    } else {
                        rc = g_origDxConvString6(input, inputBytes, inputFmt, output, outputBytes, outputFmt);
                    }
                    tl_in_dxconv = false;
                    return rc;
                }
                std::string tr;
                bool hit = wolf_try_translate_sjis(input, (int)srcLen, tr);
                int effInFmt = hit ? 65001 : (inputFmt == 936 ? 932 : inputFmt);
                int rc = hit ? g_origDxConvString6(tr.c_str(), (int)tr.size(), 65001, output, outputBytes, outputFmt)
                             : g_origDxConvString6(input, inputBytes, effInFmt, output, outputBytes, outputFmt);
                tl_in_dxconv = false;
                return rc;
            }
            tl_in_dxconv = false;
        }
        return g_origDxConvString6(input, inputBytes, inputFmt, output, outputBytes, outputFmt);
    }

    void install_wolf_dxlib_inline_hooks() {
        HMODULE hMain = GetModuleHandleW(nullptr);
        if (!hMain) return;
        // 1) Wolf RPG v2.0~v2.22 DxLib::ConvString (5-arg): sub esp, 8; cmp dword ptr [imm32], 0; jne +5; call ...; mov eax, [esp+10h]
        const uint8_t pat5[] = {
            0x83, 0xEC, 0x08, 0x83, 0x3D, 0, 0, 0, 0, 0x00, 0x75, 0, 0xE8, 0, 0, 0, 0, 0x8B, 0x44, 0x24, 0x10
        };
        const uint8_t msk5[] = {
            1, 1, 1, 1, 1, 0, 0, 0, 0, 1, 1, 0, 1, 0, 0, 0, 0, 1, 1, 1, 1
        };
        if (void* fn5 = find_pattern_in_module(hMain, pat5, msk5, sizeof(pat5))) {
            g_origDxConvString5 = (FnDxConvString5)install_x86_trampoline_10(fn5, (void*)Hook_DxConvString5);
            char buf[128];
            snprintf(buf, sizeof(buf), "Wolf inline hook DxLib::ConvString5 installed target=%p tramp=%p", fn5, (void*)g_origDxConvString5);
            hook_log(buf);
            return;
        }

        // 2) Wolf RPG v2.24~v3.x DxLib::ConvString (6-arg): sub esp, 0Ch; cmp dword ptr [imm32], 0; jne +?; call ...
        const uint8_t pat6[] = {
            0x83, 0xEC, 0x0C, 0x83, 0x3D, 0, 0, 0, 0, 0x00, 0x75, 0, 0xE8
        };
        const uint8_t msk6[] = {
            1, 1, 1, 1, 1, 0, 0, 0, 0, 1, 1, 0, 1
        };
        if (void* fn6 = find_pattern_in_module(hMain, pat6, msk6, sizeof(pat6))) {
            g_origDxConvString6 = (FnDxConvString6)install_x86_trampoline_10(fn6, (void*)Hook_DxConvString6);
            char buf[128];
            snprintf(buf, sizeof(buf), "Wolf inline hook DxLib::ConvString6 installed target=%p tramp=%p", fn6, (void*)g_origDxConvString6);
            hook_log(buf);
            return;
        }
        hook_log("WARN: DxLib::ConvString signature not matched in main executable");
    }
#endif

    bool file_exists_w(const std::wstring& path) {
        return GetFileAttributesW(path.c_str()) != INVALID_FILE_ATTRIBUTES;
    }

    bool detect_wolf_rpg_dir(const std::wstring& dir) {
        return file_exists_w(dir + L"\\Data\\BasicData.wolf") ||
               file_exists_w(dir + L"\\Data.wolf") ||
               file_exists_w(dir + L"\\Data\\BasicData\\Game.dat") ||
               file_exists_w(dir + L"\\Data\\BasicData\\SysDataBase.dat") ||
               (file_exists_w(dir + L"\\GuruguruSMF4.dll") && file_exists_w(dir + L"\\Data"));
    }

    void seed_wolf_save_isolation(const std::wstring& dir) {
        std::wstring origSave = dir + L"\\Save";
        std::wstring isoSave = dir + L"\\Save_TCNext";
        DWORD origAttr = GetFileAttributesW(origSave.c_str());
        if (origAttr == INVALID_FILE_ATTRIBUTES || !(origAttr & FILE_ATTRIBUTE_DIRECTORY)) {
            return;
        }
        if (GetFileAttributesW(isoSave.c_str()) != INVALID_FILE_ATTRIBUTES) {
            return;
        }
        if (!CreateDirectoryW(isoSave.c_str(), nullptr)) return;
        WIN32_FIND_DATAW fd{};
        HANDLE hFind = FindFirstFileW((origSave + L"\\*").c_str(), &fd);
        if (hFind == INVALID_HANDLE_VALUE) return;
        int copied = 0;
        do {
            if (fd.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY) continue;
            std::wstring src = origSave + L"\\" + fd.cFileName;
            std::wstring dst = isoSave + L"\\" + fd.cFileName;
            if (CopyFileW(src.c_str(), dst.c_str(), TRUE)) ++copied;
        } while (FindNextFileW(hFind, &fd));
        FindClose(hFind);
        hook_log("Wolf Save isolation seeded Save -> Save_TCNext files=" + std::to_string(copied));
    }

    std::atomic<uint64_t> g_wolf_path_fixes{0};

    bool looks_like_filepath_ansi(const char* s, size_t len) {
        if (!s || len < 2) return false;
        // 1. 盘符绝对路径 (如 D:\... 或 C:/...) 或 UNC 路径 (\\...)
        if (len >= 3 &&
            ((s[0] >= 'A' && s[0] <= 'Z') || (s[0] >= 'a' && s[0] <= 'z')) &&
            s[1] == ':' && (s[2] == '\\' || s[2] == '/')) {
            return true;
        }
        if (len >= 2 && s[0] == '\\' && s[1] == '\\') return true;

        // 2. 常见游戏资源相对路径前缀 (Data/, Save/, ./, ../)
        auto starts_ci = [&](const char* pref) -> bool {
            size_t plen = strlen(pref);
            if (len < plen) return false;
            for (size_t i = 0; i < plen; ++i) {
                char a = s[i];
                char b = pref[i];
                if (a >= 'A' && a <= 'Z') a = (char)(a - 'A' + 'a');
                if (b >= 'A' && b <= 'Z') b = (char)(b - 'A' + 'a');
                if (a != b) return false;
            }
            return true;
        };
        if (starts_ci("data\\") || starts_ci("data/") ||
            starts_ci("save\\") || starts_ci("save/") ||
            starts_ci("save_tcnext\\") || starts_ci("save_tcnext/") ||
            starts_ci(".\\") || starts_ci("./") ||
            starts_ci("..\\") || starts_ci("../")) {
            return true;
        }

        // 3. 已知资源/程序扩展名结尾（注意绝不把 Shift-JIS 尾字节 0x5C 如 ソ/能/表 误判为路径！）
        if (len >= 4) {
            std::string tail;
            size_t start = len > 8 ? len - 8 : 0;
            for (size_t i = start; i < len; ++i) {
                char c = s[i];
                if (c >= 'A' && c <= 'Z') c = (char)(c - 'A' + 'a');
                tail.push_back(c);
            }
            static const char* kExts[] = {
                ".wolf", ".dat", ".mps", ".png", ".jpg", ".jpeg", ".bmp",
                ".ogg", ".wav", ".mp3", ".mid", ".midi", ".ttf", ".otf",
                ".ini", ".exe", ".dll", ".sav", ".txt", ".log", ".mp4", ".avi", ".wmv",
                ".common", ".project", ".tile"
            };
            for (const char* ext : kExts) {
                size_t elen = strlen(ext);
                if (tail.size() >= elen && tail.compare(tail.size() - elen, elen, ext) == 0) {
                    return true;
                }
            }
        }
        return false;
    }

    size_t wolf_match_exe_dir_acp_prefix(const char* s, size_t len) {
        if (g_exe_dir_acp.empty() || len < g_exe_dir_acp.size()) return 0;
        size_t plen = g_exe_dir_acp.size();
        for (size_t i = 0; i < plen; ++i) {
            unsigned char a = (unsigned char)s[i];
            unsigned char b = (unsigned char)g_exe_dir_acp[i];
            if (a == '/' || a == '\\') {
                if (b != '/' && b != '\\') return 0;
                continue;
            }
            if (a < 0x80 && b < 0x80) {
                if (a >= 'A' && a <= 'Z') a = (unsigned char)(a - 'A' + 'a');
                if (b >= 'A' && b <= 'Z') b = (unsigned char)(b - 'A' + 'a');
            }
            if (a != b) return 0;
        }
        if (len > plen && s[plen] != '\\' && s[plen] != '/') return 0;
        return plen;
    }

    std::wstring decode_ansi_cp_orig(UINT cp, const char* s, size_t len) {
        if (!s || len == 0 || !g_origMultiByteToWideChar) return L"";
        int wlen = g_origMultiByteToWideChar(cp, 0, s, (int)len, nullptr, 0);
        if (wlen <= 0 || wlen >= 4096) return L"";
        std::wstring w((size_t)wlen, L'\0');
        g_origMultiByteToWideChar(cp, 0, s, (int)len, &w[0], wlen);
        return w;
    }

    // 解决中文 Windows (CP936) 下 WOLF RPG 混合编码路径难题：
    // 例: "D:\[GBK:游戏]\SampleGame/Data/BGM/94_[SJIS:希望の光].ogg"
    // 前缀按宿主系统真实路径 (g_exe_dir_w) 保真，后缀游戏资源名按 CP932 (Shift-JIS) 还原！
    bool wolf_decode_mixed_path_to_wide(const char* s, size_t len, std::wstring& outW) {
        if (!s || len == 0 || g_host_acp == 932 || !g_origMultiByteToWideChar) return false;
        if (!has_non_ascii_bytes(s, len)) return false;

        // 1) 命中游戏根目录前缀（包含中文父目录如 D:\游戏\SampleGame）
        size_t pfx = wolf_match_exe_dir_acp_prefix(s, len);
        if (pfx > 0) {
            outW = g_exe_dir_w;
            if (len > pfx) {
                const char* tail = s + pfx;
                size_t tailLen = len - pfx;
                if (!has_non_ascii_bytes(tail, tailLen)) {
                    for (size_t i = 0; i < tailLen; ++i) {
                        outW.push_back((wchar_t)(unsigned char)tail[i]);
                    }
                } else {
                    // 先检查本机是否真存在 CP_ACP 命名文件；否则按游戏原版 CP932 解码资源后缀
                    std::wstring acpTail = decode_ansi_cp_orig(g_host_acp, tail, tailLen);
                    std::wstring acpFull = g_exe_dir_w + acpTail;
                    if (!acpTail.empty() && GetFileAttributesW(acpFull.c_str()) != INVALID_FILE_ATTRIBUTES) {
                        outW = acpFull;
                    } else {
                        std::wstring sjisTail = decode_ansi_cp_orig(932, tail, tailLen);
                        if (sjisTail.empty()) return false;
                        outW += sjisTail;
                    }
                }
            }
            uint64_t n = g_wolf_path_fixes.fetch_add(1, std::memory_order_relaxed) + 1;
            if (n <= 15) {
                hook_log("[WOLF_PATH #" + std::to_string(n) + "] -> " + wide_to_utf8(outW.c_str(), (int)outW.size()));
            }
            return true;
        }

        // 2) 其他绝对路径（如 C:\Users\中文名\... 或 C:\Windows\...）：绝不改 CP932，交还系统 CP936
        if ((len >= 3 && ((s[0] >= 'A' && s[0] <= 'Z') || (s[0] >= 'a' && s[0] <= 'z')) && s[1] == ':' && (s[2] == '\\' || s[2] == '/')) ||
            (len >= 2 && s[0] == '\\' && s[1] == '\\')) {
            return false;
        }

        // 3) 相对资源路径（如 Data/BGM/94_希望の光_PoM.ogg 或 94_希望の光_PoM.ogg）
        std::wstring acpRel = decode_ansi_cp_orig(g_host_acp, s, len);
        if (!acpRel.empty()) {
            std::wstring testLocal = g_exe_dir_w + L"\\" + acpRel;
            if (GetFileAttributesW(testLocal.c_str()) != INVALID_FILE_ATTRIBUTES) {
                return false;
            }
        }
        std::wstring sjisRel = decode_ansi_cp_orig(932, s, len);
        if (sjisRel.empty()) return false;
        outW = std::move(sjisRel);
        uint64_t n = g_wolf_path_fixes.fetch_add(1, std::memory_order_relaxed) + 1;
        if (n <= 15) {
            hook_log("[WOLF_PATH_REL #" + std::to_string(n) + "] -> " + wide_to_utf8(outW.c_str(), (int)outW.size()));
        }
        return true;
    }

    bool has_non_ascii_bytes(const char* s, size_t len) {
        for (size_t i = 0; i < len; ++i) {
            if ((unsigned char)s[i] >= 0x80) return true;
        }
        return false;
    }

    int WINAPI Hook_MultiByteToWideChar(
        UINT CodePage,
        DWORD dwFlags,
        LPCCH lpMultiByteStr,
        int cbMultiByte,
        LPWSTR lpWideCharStr,
        int cchWideChar
    ) {
        if (!g_origMultiByteToWideChar) return 0;
        if (g_is_wolf.load(std::memory_order_relaxed) && !tl_in_mbtw &&
            lpMultiByteStr && cbMultiByte != 0 &&
            (CodePage == 932 || CodePage == 936 || CodePage == CP_ACP || CodePage == 0)) {
            bool includeNul = (cbMultiByte < 0);
            size_t srcLen = includeNul ? strnlen(lpMultiByteStr, 4096) : (size_t)cbMultiByte;
            if (srcLen >= 2 && srcLen < 4096 && has_non_ascii_bytes(lpMultiByteStr, srcLen)) {
                auto write_wide_out = [&](const std::wstring& wout) -> int {
                    int wlen = (int)wout.size();
                    int need = wlen + (includeNul ? 1 : 0);
                    if (cchWideChar == 0) return need;
                    if (lpWideCharStr && cchWideChar > 0) {
                        int copyChars = wlen;
                        if (includeNul) {
                            if (copyChars >= cchWideChar) copyChars = cchWideChar - 1;
                            if (copyChars > 0) memcpy(lpWideCharStr, wout.data(), (size_t)copyChars * sizeof(wchar_t));
                            lpWideCharStr[copyChars] = L'\0';
                            return copyChars + 1;
                        } else {
                            if (copyChars > cchWideChar) copyChars = cchWideChar;
                            if (copyChars > 0) memcpy(lpWideCharStr, wout.data(), (size_t)copyChars * sizeof(wchar_t));
                            return copyChars;
                        }
                    }
                    return 0;
                };

                if (looks_like_filepath_ansi(lpMultiByteStr, srcLen)) {
                    tl_in_mbtw = true;
                    std::wstring fixedW;
                    bool fixed = wolf_decode_mixed_path_to_wide(lpMultiByteStr, srcLen, fixedW);
                    tl_in_mbtw = false;
                    if (fixed && !fixedW.empty()) {
                        return write_wide_out(fixedW);
                    }
                    return g_origMultiByteToWideChar(CodePage, dwFlags, lpMultiByteStr, cbMultiByte, lpWideCharStr, cchWideChar);
                }

                tl_in_mbtw = true;
                // 用原始 CP932 解码日文原文（绝不递归调用自身）
                int wlen = g_origMultiByteToWideChar(932, 0, lpMultiByteStr, (int)srcLen, nullptr, 0);
                if (wlen > 0 && wlen < 4096) {
                    std::wstring wsrc((size_t)wlen, L'\0');
                    g_origMultiByteToWideChar(932, 0, lpMultiByteStr, (int)srcLen, &wsrc[0], wlen);
                    std::string utf8 = wide_to_utf8(wsrc.c_str(), wlen);
                    std::string tr;
                    bool hit = lookup_or_queue_utf8(utf8, tr);
                    if (hit && !tr.empty()) {
                        int twlen = g_origMultiByteToWideChar(CP_UTF8, 0, tr.data(), (int)tr.size(), nullptr, 0);
                        if (twlen > 0) {
                            std::wstring wtr((size_t)twlen, L'\0');
                            g_origMultiByteToWideChar(CP_UTF8, 0, tr.data(), (int)tr.size(), &wtr[0], twlen);
                            tl_in_mbtw = false;
                            return write_wide_out(wtr);
                        }
                    } else if (CodePage == 936 || CodePage == CP_ACP || CodePage == 0) {
                        // 中文 Windows 下未翻译的日文原文也按 CP932 输出，避免变成 GBK 乱码
                        tl_in_mbtw = false;
                        return write_wide_out(wsrc);
                    }
                }
                tl_in_mbtw = false;
            }
        }
        return g_origMultiByteToWideChar(CodePage, dwFlags, lpMultiByteStr, cbMultiByte, lpWideCharStr, cchWideChar);
    }

    HFONT WINAPI Hook_CreateFontW(
        int cHeight, int cWidth, int cEscapement, int cOrientation, int cWeight,
        DWORD bItalic, DWORD bUnderline, DWORD bStrikeOut, DWORD iCharSet,
        DWORD iOutPrecision, DWORD iClipPrecision, DWORD iQuality,
        DWORD iPitchAndFamily, LPCWSTR pszFaceName
    ) {
        if (!g_origCreateFontW) return nullptr;
        if (g_is_wolf.load(std::memory_order_relaxed)) {
            DWORD patchedCharSet = iCharSet;
            LPCWSTR patchedFace = pszFaceName;
            if (iCharSet == SHIFTJIS_CHARSET) {
                patchedCharSet = DEFAULT_CHARSET;
            }
            if (!pszFaceName || !pszFaceName[0] ||
                wcsstr(pszFaceName, L"Gothic") != nullptr ||
                wcsstr(pszFaceName, L"Mincho") != nullptr ||
                wcsstr(pszFaceName, L"Meiryo") != nullptr ||
                wcsstr(pszFaceName, L"\u30B4\u30B7\u30C3\u30AF") != nullptr ||
                wcsstr(pszFaceName, L"\u660E\u671D") != nullptr ||
                wcsstr(pszFaceName, L"\u30E1\u30A4\u30EA\u30AA") != nullptr ||
                wcsstr(pszFaceName, L"\u3057\u306D\u304D\u3083\u3077\u3057\u3087\u3093") != nullptr ||
                wcsstr(pszFaceName, L"cinecaption") != nullptr) {
                patchedFace = L"Microsoft YaHei";
                patchedCharSet = DEFAULT_CHARSET;
            }
            return g_origCreateFontW(
                cHeight, cWidth, cEscapement, cOrientation, cWeight,
                bItalic, bUnderline, bStrikeOut, patchedCharSet,
                iOutPrecision, iClipPrecision, iQuality, iPitchAndFamily, patchedFace
            );
        }
        return g_origCreateFontW(
            cHeight, cWidth, cEscapement, cOrientation, cWeight,
            bItalic, bUnderline, bStrikeOut, iCharSet,
            iOutPrecision, iClipPrecision, iQuality, iPitchAndFamily, pszFaceName
        );
    }

    BOOL WINAPI Hook_GetTextExtentPoint32W(HDC hdc, LPCWSTR lpString, int c, LPSIZE psizl) {
        if (lpString && c > 0 && g_origGetTextExtentPoint32W) {
            std::string utf8 = wide_to_utf8(lpString, c);
            std::string tr;
            if (lookup_or_queue_utf8(utf8, tr)) {
                std::wstring wtr = utf8_to_wide(tr);
                return g_origGetTextExtentPoint32W(hdc, wtr.c_str(), (int)wtr.size(), psizl);
            }
        }
        return g_origGetTextExtentPoint32W ? g_origGetTextExtentPoint32W(hdc, lpString, c, psizl) : FALSE;
    }

    bool redirect_wolf_save_path_a(const char* orig, std::string& out) {
        if (!orig || !orig[0]) return false;
        std::string s(orig);
        std::string low = s;
        for (char& c : low) if (c >= 'A' && c <= 'Z') c = (char)(c - 'A' + 'a');
        if (low.find("save_tcnext") != std::string::npos) return false;
        size_t pos = std::string::npos;
        if (low.rfind("save\\", 0) == 0 || low.rfind("save/", 0) == 0) {
            pos = 0;
        } else {
            size_t p1 = low.find("\\save\\");
            size_t p2 = low.find("/save/");
            size_t p3 = low.find("\\save/");
            size_t p4 = low.find("/save\\");
            pos = p1;
            if (p2 != std::string::npos && (pos == std::string::npos || p2 < pos)) pos = p2;
            if (p3 != std::string::npos && (pos == std::string::npos || p3 < pos)) pos = p3;
            if (p4 != std::string::npos && (pos == std::string::npos || p4 < pos)) pos = p4;
            if (pos != std::string::npos) pos += 1;
        }
        if (pos == std::string::npos) return false;
        out = s.substr(0, pos) + "Save_TCNext" + s.substr(pos + 4);
        CreateDirectoryW((g_exe_dir_w + L"\\Save_TCNext").c_str(), nullptr);
        return true;
    }

    bool redirect_wolf_save_path_w(const wchar_t* orig, std::wstring& out) {
        if (!orig || !orig[0]) return false;
        std::wstring s(orig);
        std::wstring low = s;
        for (wchar_t& c : low) if (c >= L'A' && c <= L'Z') c = (wchar_t)(c - L'A' + L'a');
        if (low.find(L"save_tcnext") != std::wstring::npos) return false;
        size_t pos = std::wstring::npos;
        if (low.rfind(L"save\\", 0) == 0 || low.rfind(L"save/", 0) == 0) {
            pos = 0;
        } else {
            size_t p1 = low.find(L"\\save\\");
            size_t p2 = low.find(L"/save/");
            size_t p3 = low.find(L"\\save/");
            size_t p4 = low.find(L"/save\\");
            pos = p1;
            if (p2 != std::wstring::npos && (pos == std::wstring::npos || p2 < pos)) pos = p2;
            if (p3 != std::wstring::npos && (pos == std::wstring::npos || p3 < pos)) pos = p3;
            if (p4 != std::wstring::npos && (pos == std::wstring::npos || p4 < pos)) pos = p4;
            if (pos != std::wstring::npos) pos += 1;
        }
        if (pos == std::wstring::npos) return false;
        out = s.substr(0, pos) + L"Save_TCNext" + s.substr(pos + 4);
        CreateDirectoryW((g_exe_dir_w + L"\\Save_TCNext").c_str(), nullptr);
        return true;
    }

    HANDLE WINAPI Hook_CreateFileA(
        LPCSTR lpFileName, DWORD dwDesiredAccess, DWORD dwShareMode,
        LPSECURITY_ATTRIBUTES lpSecurityAttributes, DWORD dwCreationDisposition,
        DWORD dwFlagsAndAttributes, HANDLE hTemplateFile
    ) {
        if (!g_origCreateFileA) return INVALID_HANDLE_VALUE;
        if (g_is_wolf.load(std::memory_order_relaxed) && !tl_in_createfile && lpFileName) {
            tl_in_createfile = true;
            std::string redir;
            bool changed = redirect_wolf_save_path_a(lpFileName, redir);
            const char* eff = changed ? redir.c_str() : lpFileName;
            size_t elen = strnlen(eff, 4096);
            std::wstring fixedW;
            bool fixedPath = g_origCreateFileW && elen > 0 && elen < 4096 &&
                             wolf_decode_mixed_path_to_wide(eff, elen, fixedW);
            tl_in_createfile = false;
            if (fixedPath && !fixedW.empty()) {
                return g_origCreateFileW(
                    fixedW.c_str(), dwDesiredAccess, dwShareMode,
                    lpSecurityAttributes, dwCreationDisposition, dwFlagsAndAttributes, hTemplateFile
                );
            }
            if (changed) {
                return g_origCreateFileA(
                    redir.c_str(), dwDesiredAccess, dwShareMode,
                    lpSecurityAttributes, dwCreationDisposition, dwFlagsAndAttributes, hTemplateFile
                );
            }
        }
        return g_origCreateFileA(
            lpFileName, dwDesiredAccess, dwShareMode,
            lpSecurityAttributes, dwCreationDisposition, dwFlagsAndAttributes, hTemplateFile
        );
    }

    HANDLE WINAPI Hook_CreateFileW(
        LPCWSTR lpFileName, DWORD dwDesiredAccess, DWORD dwShareMode,
        LPSECURITY_ATTRIBUTES lpSecurityAttributes, DWORD dwCreationDisposition,
        DWORD dwFlagsAndAttributes, HANDLE hTemplateFile
    ) {
        if (!g_origCreateFileW) return INVALID_HANDLE_VALUE;
        if (g_is_wolf.load(std::memory_order_relaxed) && !tl_in_createfile && lpFileName) {
            tl_in_createfile = true;
            std::wstring redir;
            bool changed = redirect_wolf_save_path_w(lpFileName, redir);
            tl_in_createfile = false;
            if (changed) {
                return g_origCreateFileW(
                    redir.c_str(), dwDesiredAccess, dwShareMode,
                    lpSecurityAttributes, dwCreationDisposition, dwFlagsAndAttributes, hTemplateFile
                );
            }
        }
        return g_origCreateFileW(
            lpFileName, dwDesiredAccess, dwShareMode,
            lpSecurityAttributes, dwCreationDisposition, dwFlagsAndAttributes, hTemplateFile
        );
    }

    DWORD WINAPI Hook_timeGetTime() {
        if (!g_origTimeGetTime) return GetTickCount();
        DWORD realNow = g_origTimeGetTime();
        std::lock_guard<std::mutex> lk(g_clock_mtx);
        if (!g_tgt_inited) {
            g_tgt_inited = true;
            g_tgt_base_real = realNow;
            g_tgt_base_scaled = (double)realNow;
            return realNow;
        }
        DWORD delta = realNow - g_tgt_base_real;
        return (DWORD)(g_tgt_base_scaled + (double)delta * g_speed_mult);
    }

    BOOL WINAPI Hook_QueryPerformanceCounter(LARGE_INTEGER* lpPerformanceCount) {
        if (!g_origQueryPerformanceCounter) return FALSE;
        LARGE_INTEGER realNow{};
        if (!g_origQueryPerformanceCounter(&realNow)) return FALSE;
        if (lpPerformanceCount) {
            std::lock_guard<std::mutex> lk(g_clock_mtx);
            if (!g_qpc_inited) {
                g_qpc_inited = true;
                g_qpc_base_real = realNow;
                g_qpc_base_scaled = (double)realNow.QuadPart;
                *lpPerformanceCount = realNow;
            } else {
                double delta = (double)(realNow.QuadPart - g_qpc_base_real.QuadPart);
                lpPerformanceCount->QuadPart = (LONGLONG)(g_qpc_base_scaled + delta * g_speed_mult);
            }
        }
        return TRUE;
    }

    void set_native_speed_mult(double mult) {
        if (mult < 1.0) mult = 1.0;
        if (mult > 8.0) mult = 8.0;
        std::lock_guard<std::mutex> lk(g_clock_mtx);
        if (g_tgt_inited && g_origTimeGetTime) {
            DWORD r = g_origTimeGetTime();
            g_tgt_base_scaled += (double)(r - g_tgt_base_real) * g_speed_mult;
            g_tgt_base_real = r;
        }
        if (g_qpc_inited && g_origQueryPerformanceCounter) {
            LARGE_INTEGER r{};
            if (g_origQueryPerformanceCounter(&r)) {
                g_qpc_base_scaled += (double)(r.QuadPart - g_qpc_base_real.QuadPart) * g_speed_mult;
                g_qpc_base_real = r;
            }
        }
        g_speed_mult = mult;
        hook_log("Native speed set to " + std::to_string(mult) + "x");
    }

    BOOL WINAPI Hook_TextOutW(HDC hdc, int x, int y, LPCWSTR lpString, int c) {
        if (lpString && c > 0 && g_origTextOutW) {
            std::string utf8 = wide_to_utf8(lpString, c);
            std::string tr;
            if (lookup_or_queue_utf8(utf8, tr)) {
                std::wstring wtr = utf8_to_wide(tr);
                return g_origTextOutW(hdc, x, y, wtr.c_str(), (int)wtr.size());
            }
        }
        return g_origTextOutW ? g_origTextOutW(hdc, x, y, lpString, c) : FALSE;
    }

    BOOL WINAPI Hook_ExtTextOutW(HDC hdc, int x, int y, UINT options, const RECT* lprect, LPCWSTR lpString, UINT c, const INT* lpDx) {
        if (lpString && c > 0 && !(options & ETO_GLYPH_INDEX) && g_origExtTextOutW) {
            std::string utf8 = wide_to_utf8(lpString, (int)c);
            std::string tr;
            if (lookup_or_queue_utf8(utf8, tr)) {
                std::wstring wtr = utf8_to_wide(tr);
                return g_origExtTextOutW(hdc, x, y, options, lprect, wtr.c_str(), (UINT)wtr.size(), nullptr);
            }
        }
        return g_origExtTextOutW ? g_origExtTextOutW(hdc, x, y, options, lprect, lpString, c, lpDx) : FALSE;
    }

    int WINAPI Hook_DrawTextW(HDC hdc, LPCWSTR lpchText, int cchText, LPRECT lprc, UINT format) {
        if (lpchText && cchText != 0 && g_origDrawTextW) {
            int len = cchText < 0 ? (int)wcslen(lpchText) : cchText;
            std::string utf8 = wide_to_utf8(lpchText, len);
            std::string tr;
            if (lookup_or_queue_utf8(utf8, tr)) {
                std::wstring wtr = utf8_to_wide(tr);
                return g_origDrawTextW(hdc, wtr.c_str(), (int)wtr.size(), lprc, format);
            }
        }
        return g_origDrawTextW ? g_origDrawTextW(hdc, lpchText, cchText, lprc, format) : 0;
    }

    BOOL WINAPI Hook_TextOutA(HDC hdc, int x, int y, LPCSTR lpString, int c) {
        if (lpString && c > 0 && g_origTextOutW) {
            std::wstring wsrc = ansi_to_wide(lpString, c);
            std::string utf8 = wide_to_utf8(wsrc.c_str(), (int)wsrc.size());
            std::string tr;
            if (lookup_or_queue_utf8(utf8, tr)) {
                std::wstring wtr = utf8_to_wide(tr);
                return g_origTextOutW(hdc, x, y, wtr.c_str(), (int)wtr.size());
            }
        }
        return g_origTextOutA ? g_origTextOutA(hdc, x, y, lpString, c) : FALSE;
    }

    int WINAPI Hook_DrawTextA(HDC hdc, LPCSTR lpchText, int cchText, LPRECT lprc, UINT format) {
        if (lpchText && cchText != 0 && g_origDrawTextW) {
            int len = cchText < 0 ? (int)strlen(lpchText) : cchText;
            std::wstring wsrc = ansi_to_wide(lpchText, len);
            std::string utf8 = wide_to_utf8(wsrc.c_str(), (int)wsrc.size());
            std::string tr;
            if (lookup_or_queue_utf8(utf8, tr)) {
                std::wstring wtr = utf8_to_wide(tr);
                return g_origDrawTextW(hdc, wtr.c_str(), (int)wtr.size(), lprc, format);
            }
        }
        return g_origDrawTextA ? g_origDrawTextA(hdc, lpchText, cchText, lprc, format) : 0;
    }

    bool is_ptr_readable(const void* ptr, size_t len) {
        MEMORY_BASIC_INFORMATION mbi{};
        if (VirtualQuery(ptr, &mbi, sizeof(mbi)) == 0) return false;
        if (mbi.State != MEM_COMMIT) return false;
        DWORD p = mbi.Protect & 0xFF;
        bool readable = (p == PAGE_READONLY || p == PAGE_READWRITE || p == PAGE_WRITECOPY ||
                         p == PAGE_EXECUTE_READ || p == PAGE_EXECUTE_READWRITE || p == PAGE_EXECUTE_WRITECOPY);
        if (!readable) return false;
        uintptr_t end = (uintptr_t)mbi.BaseAddress + mbi.RegionSize;
        return ((uintptr_t)ptr + len) <= end;
    }

    int patch_module_iat_safe(HMODULE mod, const char* dll_name, const char* func_name, void* hook_fn, void** orig_out) {
        if (!mod || !is_ptr_readable(mod, sizeof(IMAGE_DOS_HEADER))) return 0;
        auto base = (uintptr_t)mod;
        auto dos = (PIMAGE_DOS_HEADER)base;
        if (dos->e_magic != IMAGE_DOS_SIGNATURE || dos->e_lfanew <= 0 || dos->e_lfanew > 0x10000) return 0;
        auto nt = (PIMAGE_NT_HEADERS)(base + dos->e_lfanew);
        if (!is_ptr_readable(nt, sizeof(IMAGE_NT_HEADERS)) || nt->Signature != IMAGE_NT_SIGNATURE) return 0;
        DWORD imgSize = nt->OptionalHeader.SizeOfImage;
        auto dir = nt->OptionalHeader.DataDirectory[IMAGE_DIRECTORY_ENTRY_IMPORT];
        if (!dir.VirtualAddress || dir.VirtualAddress >= imgSize) return 0;

        int patched = 0;
        auto imp = (PIMAGE_IMPORT_DESCRIPTOR)(base + dir.VirtualAddress);
        while (is_ptr_readable(imp, sizeof(IMAGE_IMPORT_DESCRIPTOR)) && imp->Name != 0) {
            if (imp->Name >= imgSize || imp->OriginalFirstThunk == 0 || imp->OriginalFirstThunk >= imgSize ||
                imp->FirstThunk == 0 || imp->FirstThunk >= imgSize) {
                // 严禁在 OriginalFirstThunk==0 时回退读取 FirstThunk（里面是运行时地址而非 RVA，会 0xC0000005 崩溃！）
                ++imp;
                continue;
            }
            const char* name = (const char*)(base + imp->Name);
            if (is_ptr_readable(name, 16) && _stricmp(name, dll_name) == 0) {
                auto thunk = (PIMAGE_THUNK_DATA)(base + imp->FirstThunk);
                auto orig_thunk = (PIMAGE_THUNK_DATA)(base + imp->OriginalFirstThunk);
                while (is_ptr_readable(orig_thunk, sizeof(IMAGE_THUNK_DATA)) &&
                       is_ptr_readable(thunk, sizeof(IMAGE_THUNK_DATA)) &&
                       orig_thunk->u1.AddressOfData != 0) {
                    if (!(orig_thunk->u1.Ordinal & IMAGE_ORDINAL_FLAG)) {
                        DWORD rva = (DWORD)orig_thunk->u1.AddressOfData;
                        if (rva < imgSize) {
                            auto fn = (PIMAGE_IMPORT_BY_NAME)(base + rva);
                            if (is_ptr_readable(fn, 32) && strncmp((const char*)fn->Name, func_name, 64) == 0) {
                                DWORD oldProt = 0;
                                if (VirtualProtect(&thunk->u1.Function, sizeof(uintptr_t), PAGE_READWRITE, &oldProt)) {
                                    if (*orig_out == nullptr) *orig_out = (void*)thunk->u1.Function;
                                    thunk->u1.Function = (uintptr_t)hook_fn;
                                    VirtualProtect(&thunk->u1.Function, sizeof(uintptr_t), oldProt, &oldProt);
                                    ++patched;
                                }
                            }
                        }
                    }
                    ++thunk;
                    ++orig_thunk;
                }
            }
            ++imp;
        }
        return patched;
    }

    void install_safe_gdi_iat_hooks(bool wolfMode) {
        HMODULE hGdi = GetModuleHandleW(L"gdi32.dll");
        HMODULE hUsr = GetModuleHandleW(L"user32.dll");
        HMODULE hK32 = GetModuleHandleW(L"kernel32.dll");
        HMODULE hMm = GetModuleHandleW(L"winmm.dll");
        if (hGdi) {
            if (!g_origTextOutW) g_origTextOutW = (FnTextOutW)GetProcAddress(hGdi, "TextOutW");
            if (!g_origExtTextOutW) g_origExtTextOutW = (FnExtTextOutW)GetProcAddress(hGdi, "ExtTextOutW");
            if (!g_origTextOutA) g_origTextOutA = (FnTextOutA)GetProcAddress(hGdi, "TextOutA");
            if (!g_origGetTextExtentPoint32W) g_origGetTextExtentPoint32W = (FnGetTextExtentPoint32W)GetProcAddress(hGdi, "GetTextExtentPoint32W");
            if (!g_origCreateFontW) g_origCreateFontW = (FnCreateFontW)GetProcAddress(hGdi, "CreateFontW");
        }
        if (hUsr) {
            if (!g_origDrawTextW) g_origDrawTextW = (FnDrawTextW)GetProcAddress(hUsr, "DrawTextW");
            if (!g_origDrawTextA) g_origDrawTextA = (FnDrawTextA)GetProcAddress(hUsr, "DrawTextA");
        }
        if (hK32) {
            if (!g_origMultiByteToWideChar) g_origMultiByteToWideChar = (FnMultiByteToWideChar)GetProcAddress(hK32, "MultiByteToWideChar");
            if (!g_origCreateFileA) g_origCreateFileA = (FnCreateFileA)GetProcAddress(hK32, "CreateFileA");
            if (!g_origCreateFileW) g_origCreateFileW = (FnCreateFileW)GetProcAddress(hK32, "CreateFileW");
            if (!g_origQueryPerformanceCounter) g_origQueryPerformanceCounter = (FnQueryPerformanceCounter)GetProcAddress(hK32, "QueryPerformanceCounter");
        }
        if (hMm) {
            if (!g_origTimeGetTime) g_origTimeGetTime = (FnTimeGetTime)GetProcAddress(hMm, "timeGetTime");
        }

        int total = 0;
        int wolfSlots = 0;
        HMODULE hMainExe = GetModuleHandleW(nullptr);
        if (wolfMode && hMainExe) {
            // Wolf RPG 核心 Hook 仅打在主程序 Game.exe 的 IAT 上，绝不干扰系统 DLL 内部调用
            wolfSlots += patch_module_iat_safe(hMainExe, "kernel32.dll", "MultiByteToWideChar", (void*)Hook_MultiByteToWideChar, (void**)&g_origMultiByteToWideChar);
            wolfSlots += patch_module_iat_safe(hMainExe, "gdi32.dll", "CreateFontW", (void*)Hook_CreateFontW, (void**)&g_origCreateFontW);
            wolfSlots += patch_module_iat_safe(hMainExe, "gdi32.dll", "GetTextExtentPoint32W", (void*)Hook_GetTextExtentPoint32W, (void**)&g_origGetTextExtentPoint32W);
            wolfSlots += patch_module_iat_safe(hMainExe, "kernel32.dll", "CreateFileA", (void*)Hook_CreateFileA, (void**)&g_origCreateFileA);
            wolfSlots += patch_module_iat_safe(hMainExe, "kernel32.dll", "CreateFileW", (void*)Hook_CreateFileW, (void**)&g_origCreateFileW);
            if (g_origTimeGetTime) {
                wolfSlots += patch_module_iat_safe(hMainExe, "winmm.dll", "timeGetTime", (void*)Hook_timeGetTime, (void**)&g_origTimeGetTime);
            }
            wolfSlots += patch_module_iat_safe(hMainExe, "kernel32.dll", "QueryPerformanceCounter", (void*)Hook_QueryPerformanceCounter, (void**)&g_origQueryPerformanceCounter);
        }

        HANDLE snap = CreateToolhelp32Snapshot(TH32CS_SNAPMODULE, GetCurrentProcessId());
        if (snap == INVALID_HANDLE_VALUE) return;
        MODULEENTRY32W me{};
        me.dwSize = sizeof(me);
        if (Module32FirstW(snap, &me)) {
            do {
                if (_wcsicmp(me.szModule, L"TCNativeHook32.dll") == 0 ||
                    _wcsicmp(me.szModule, L"TCNativeHook64.dll") == 0) {
                    continue;
                }
                total += patch_module_iat_safe(me.hModule, "gdi32.dll", "TextOutW", (void*)Hook_TextOutW, (void**)&g_origTextOutW);
                total += patch_module_iat_safe(me.hModule, "gdi32.dll", "ExtTextOutW", (void*)Hook_ExtTextOutW, (void**)&g_origExtTextOutW);
                total += patch_module_iat_safe(me.hModule, "gdi32.dll", "TextOutA", (void*)Hook_TextOutA, (void**)&g_origTextOutA);
                total += patch_module_iat_safe(me.hModule, "user32.dll", "DrawTextW", (void*)Hook_DrawTextW, (void**)&g_origDrawTextW);
                total += patch_module_iat_safe(me.hModule, "user32.dll", "DrawTextA", (void*)Hook_DrawTextA, (void**)&g_origDrawTextA);
            } while (Module32NextW(snap, &me));
        }
        CloseHandle(snap);
        hook_log("safe GDI/Wolf IAT hooks installed: gdi_slots=" + std::to_string(total) +
                 " wolf_slots=" + std::to_string(wolfSlots));
#ifndef _WIN64
        if (wolfMode) {
            install_wolf_dxlib_inline_hooks();
        }
#endif
    }

    // ==================== WebSocket 实时双向同步线程 ====================
    bool ws_send_text(SOCKET s, const std::string& text) {
        std::vector<uint8_t> frame;
        size_t len = text.size();
        frame.reserve(len + 14);
        frame.push_back(0x81);
        if (len < 126) {
            frame.push_back(0x80 | (uint8_t)len);
        } else if (len < 65536) {
            frame.push_back(0x80 | 126);
            frame.push_back((uint8_t)((len >> 8) & 0xFF));
            frame.push_back((uint8_t)(len & 0xFF));
        } else {
            frame.push_back(0x80 | 127);
            uint64_t l64 = (uint64_t)len;
            for (int i = 7; i >= 0; --i) {
                frame.push_back((uint8_t)((l64 >> (i * 8)) & 0xFF));
            }
        }
        uint8_t mask[4] = { 0x12, 0x34, 0x56, 0x78 };
        frame.insert(frame.end(), mask, mask + 4);
        for (size_t i = 0; i < len; ++i) {
            frame.push_back((uint8_t)text[i] ^ mask[i % 4]);
        }
        size_t sent = 0;
        while (sent < frame.size()) {
            int n = send(s, (const char*)frame.data() + sent, (int)(frame.size() - sent), 0);
            if (n <= 0) return false;
            sent += (size_t)n;
        }
        return true;
    }

    bool ws_has_data(SOCKET s, int timeout_ms) {
        fd_set fds;
        FD_ZERO(&fds);
        FD_SET(s, &fds);
        timeval tv{};
        tv.tv_sec = timeout_ms / 1000;
        tv.tv_usec = (timeout_ms % 1000) * 1000;
        return select(0, &fds, nullptr, nullptr, &tv) > 0;
    }

    bool ws_recv_text(SOCKET s, std::string& out) {
        uint8_t hdr[2];
        if (recv(s, (char*)hdr, 2, MSG_WAITALL) != 2) return false;
        uint64_t len = hdr[1] & 0x7F;
        if (len == 126) {
            uint8_t ext[2];
            if (recv(s, (char*)ext, 2, MSG_WAITALL) != 2) return false;
            len = ((uint64_t)ext[0] << 8) | ext[1];
        } else if (len == 127) {
            uint8_t ext[8];
            if (recv(s, (char*)ext, 8, MSG_WAITALL) != 8) return false;
            len = 0;
            for (int i = 0; i < 8; ++i) len = (len << 8) | ext[i];
        }
        if (len > 32 * 1024 * 1024) return false;
        out.resize((size_t)len);
        size_t got = 0;
        while (got < len) {
            int n = recv(s, &out[got], (int)(len - got), 0);
            if (n <= 0) return false;
            got += n;
        }
        return true;
    }

    DWORD WINAPI ws_thread_proc(LPVOID) {
        WSADATA wsa{};
        WSAStartup(MAKEWORD(2, 2), &wsa);

        std::string token = read_wide_file(g_exe_dir_w + L"\\.tcnext\\auth_token", true);
        std::string gameId = read_wide_file(g_exe_dir_w + L"\\.tcnext\\game_id", true);
        std::string portStr = read_wide_file(g_exe_dir_w + L"\\.tcnext\\ws_port", true);
        if (gameId.empty()) gameId = "native_game";

        int primaryPort = atoi(portStr.c_str());
        if (primaryPort <= 0 || primaryPort > 65535) primaryPort = 28765;
        hook_log("WS config: gameId=" + gameId + " primaryPort=" + std::to_string(primaryPort) +
                 " tokenLen=" + std::to_string(token.size()) + " engine=" + g_engine_tag);

        int port = primaryPort;
        int seq = 1;
        DWORD lastStatTick = GetTickCount();

        while (g_running.load()) {
            SOCKET s = socket(AF_INET, SOCK_STREAM, IPPROTO_TCP);
            if (s == INVALID_SOCKET) {
                Sleep(1000);
                continue;
            }
            sockaddr_in addr{};
            addr.sin_family = AF_INET;
            addr.sin_port = htons((u_short)port);
            addr.sin_addr.s_addr = inet_addr("127.0.0.1");

            if (connect(s, (sockaddr*)&addr, sizeof(addr)) == SOCKET_ERROR) {
                int err = WSAGetLastError();
                hook_log("WS connect 127.0.0.1:" + std::to_string(port) + " failed WSA=" + std::to_string(err));
                closesocket(s);
                port = (port == primaryPort) ? 28766 : primaryPort;
                for (int i = 0; i < 15 && g_running.load(); ++i) Sleep(100);
                continue;
            }
            hook_log("WS TCP connected 127.0.0.1:" + std::to_string(port));

            std::string req =
                "GET / HTTP/1.1\r\nHost: 127.0.0.1\r\nUpgrade: websocket\r\n"
                "Connection: Upgrade\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n"
                "Sec-WebSocket-Version: 13\r\n\r\n";
            send(s, req.c_str(), (int)req.size(), 0);
            char buf[1024] = {0};
            int hn = recv(s, buf, sizeof(buf) - 1, 0);
            if (hn <= 0 || strstr(buf, "101") == nullptr) {
                hook_log("WS upgrade failed: bytes=" + std::to_string(hn));
                closesocket(s);
                for (int i = 0; i < 15 && g_running.load(); ++i) Sleep(100);
                continue;
            }

            std::string hello = "{\"id\":\"0\",\"method\":\"hello\",\"params\":{\"authToken\":\"" +
                escape_json(token) + "\",\"engine\":\"" + escape_json(g_engine_tag) +
                "\",\"gameName\":\"RGSS/Native\",\"gameId\":\"" + escape_json(gameId) + "\"}}";
            ws_send_text(s, hello);
            std::string reply0;
            if (!ws_recv_text(s, reply0)) {
                hook_log("WS hello recv failed");
                closesocket(s);
                for (int i = 0; i < 15 && g_running.load(); ++i) Sleep(100);
                continue;
            }
            hook_log("WS hello reply: " + reply0);

            // 非阻塞管线化 WS 调度：允许最多 3 个批次同时在途，绝不因上一批慢响应卡住当前新画面的文字
            std::unordered_map<std::string, std::vector<std::string>> in_flight;
            bool conn_ok = true;

            auto handle_ws_msg = [&](const std::string& msg) {
                if (msg.find("\"method\":\"mod.") != std::string::npos ||
                    msg.find("\"method\": \"mod.") != std::string::npos) {
                    if (g_ruby_injected.load(std::memory_order_relaxed)) {
                        {
                            std::lock_guard<std::mutex> lk(g_mtx);
                            if (g_mod_cmd_q.size() >= 64) g_mod_cmd_q.pop_front();
                            g_mod_cmd_q.push_back(msg);
                            g_mod_cmd_pending.store((uint32_t)g_mod_cmd_q.size(), std::memory_order_relaxed);
                        }
                        hook_log("WS queued mod cmd: " + msg.substr(0, 140));
                    } else if (g_is_wolf.load(std::memory_order_relaxed)) {
                        // Wolf RPG 原生修改器直连响应（倍速与状态快照）
                        if (msg.find("mod.setSpeed") != std::string::npos) {
                            size_t mp = msg.find("\"multiplier\"");
                            if (mp != std::string::npos) {
                                size_t col = msg.find(':', mp);
                                if (col != std::string::npos) {
                                    double mult = atof(msg.c_str() + col + 1);
                                    if (mult >= 1.0 && mult <= 8.0) set_native_speed_mult(mult);
                                }
                            }
                        } else if (msg.find("mod.getSnapshot") != std::string::npos) {
                            double sp = 1.0;
                            { std::lock_guard<std::mutex> lk(g_clock_mtx); sp = g_speed_mult; }
                            char buf[512];
                            snprintf(
                                buf,
                                sizeof(buf),
                                "{\"id\":\"wolf\",\"method\":\"mod.snapshot\",\"params\":{\"ready\":true,\"sceneName\":\"WOLF RPG\",\"inBattle\":false,\"gold\":0,\"actors\":[],\"switches\":[],\"variables\":[],\"items\":[],\"weapons\":[],\"armors\":[],\"maps\":[],\"states\":{\"godMode\":false,\"oneHitKill\":false,\"through\":false,\"noEncounter\":false,\"speed\":%.2f,\"moveSpeed\":4}}}",
                                sp
                            );
                            std::lock_guard<std::mutex> lk(g_mtx);
                            g_ws_out_q.emplace_back(buf);
                            g_ws_out_pending.store((uint32_t)g_ws_out_q.size(), std::memory_order_relaxed);
                        }
                    }
                    return;
                }
                if (msg.find("\"text.resume\"") != std::string::npos) {
                    {
                        std::lock_guard<std::mutex> lk(g_mtx);
                        g_skip_cache.clear();
                    }
                    g_cache_version.fetch_add(1, std::memory_order_relaxed);
                    hook_log("WS text.resume: cleared skip_cache & triggered redraw");
                    return;
                }
                if (msg.find("\"text.bulkCache\"") != std::string::npos) {
                    parse_kv_dict(msg);
                    g_cache_version.fetch_add(1, std::memory_order_relaxed);
                    return;
                }
                if (msg.find("\"text.patchSingle\"") != std::string::npos) {
                    size_t sp = msg.find("\"source\":\"");
                    size_t tp = msg.find("\"translated\":\"");
                    if (sp != std::string::npos && tp != std::string::npos) {
                        sp += 10;
                        size_t se = sp;
                        while (se < msg.size() && !is_unescaped_quote(msg, se)) ++se;
                        tp += 14;
                        size_t te = tp;
                        while (te < msg.size() && !is_unescaped_quote(msg, te)) ++te;
                        if (se < msg.size() && te < msg.size()) {
                            std::string src = unescape_json(msg.substr(sp, se - sp));
                            std::string dst = unescape_json(msg.substr(tp, te - tp));
                            if (!src.empty() && !dst.empty()) {
                                std::lock_guard<std::mutex> lk(g_mtx);
                                insert_cache_entry_locked(src, dst);
                                g_cache_version.fetch_add(1, std::memory_order_relaxed);
                            }
                        }
                    }
                    return;
                }
                size_t idp = msg.find("\"id\":\"");
                if (idp == std::string::npos) return;
                idp += 6;
                size_t ide = msg.find('"', idp);
                if (ide == std::string::npos) return;
                std::string rid = msg.substr(idp, ide - idp);
                auto fit = in_flight.find(rid);
                if (fit == in_flight.end()) return;
                std::vector<std::string> batch = std::move(fit->second);
                in_flight.erase(fit);

                bool is_paused_reply = (msg.find("\"paused\":true") != std::string::npos ||
                                        msg.find("\"paused\": true") != std::string::npos);
                size_t pos = msg.find("\"translations\":[");
                if (pos != std::string::npos) {
                    pos += 16;
                    bool any_updated = false;
                    for (size_t idx = 0; idx < batch.size(); ++idx) {
                        size_t q1 = msg.find('"', pos);
                        if (q1 == std::string::npos) break;
                        size_t q2 = q1 + 1;
                        while (q2 < msg.size() && !is_unescaped_quote(msg, q2)) ++q2;
                        if (q2 >= msg.size()) break;
                        std::string val = unescape_json(msg.substr(q1 + 1, q2 - q1 - 1));
                        if (!val.empty() && val != batch[idx]) {
                            std::lock_guard<std::mutex> lk(g_mtx);
                            insert_cache_entry_locked(batch[idx], val);
                            any_updated = true;
                        } else if (!is_paused_reply && !batch[idx].empty()) {
                            std::lock_guard<std::mutex> lk(g_mtx);
                            if (g_skip_cache.size() < 2048) {
                                g_skip_cache.insert(batch[idx]);
                            }
                        }
                        g_stat_ws_recv.fetch_add(1, std::memory_order_relaxed);
                        pos = q2 + 1;
                    }
                    if (any_updated) {
                        g_cache_version.fetch_add(1, std::memory_order_relaxed);
                    }
                }
            };

            while (g_running.load() && conn_ok) {
                // 0. 优先把 Ruby 主线程回传的修改器快照/提示立即发给主控端
                if (g_ws_out_pending.load(std::memory_order_relaxed) > 0) {
                    std::vector<std::string> outs;
                    {
                        std::lock_guard<std::mutex> lk(g_mtx);
                        while (!g_ws_out_q.empty()) {
                            outs.push_back(std::move(g_ws_out_q.front()));
                            g_ws_out_q.pop_front();
                        }
                        g_ws_out_pending.store(0, std::memory_order_relaxed);
                    }
                    for (const auto& om : outs) {
                        if (!ws_send_text(s, om)) {
                            conn_ok = false;
                            break;
                        }
                        hook_log("WS sent mod reply bytes=" + std::to_string(om.size()));
                    }
                    if (!conn_ok) break;
                }

                // 1. 立即消费全部已到达的服务端回包或主动推送（不阻塞发新批次）
                while (ws_has_data(s, 0)) {
                    std::string incoming;
                    if (!ws_recv_text(s, incoming)) {
                        conn_ok = false;
                        break;
                    }
                    handle_ws_msg(incoming);
                }
                if (!conn_ok) break;

                DWORD now = GetTickCount();
                if (now - lastStatTick >= 5000) {
                    lastStatTick = now;
                    hook_log("STATS calls=" + std::to_string(g_stat_calls.load()) +
                             " hits=" + std::to_string(g_stat_hits.load()) +
                             " queued=" + std::to_string(g_stat_queued.load()) +
                             " ws_recv=" + std::to_string(g_stat_ws_recv.load()) +
                             " inflight=" + std::to_string(in_flight.size()) +
                             " cache=" + std::to_string(g_cache.size()) +
                             " ruby=" + std::string(g_ruby_injected.load() ? "1" : "0"));
                }

                // 2. 在途批次 < 3 且队列有新画面文本时，20ms 帧内合批立刻并发发出
                bool has_pending = false;
                if (in_flight.size() < 3) {
                    std::lock_guard<std::mutex> lk(g_mtx);
                    has_pending = !g_pending_q.empty();
                }

                if (has_pending) {
                    Sleep(15);
                    std::vector<std::string> batch;
                    {
                        std::lock_guard<std::mutex> lk(g_mtx);
                        while (!g_pending_q.empty() && batch.size() < 10) {
                            std::string item = std::move(g_pending_q.front());
                            g_pending_q.pop_front();
                            g_pending_set.erase(item);
                            // 发出前二次核验是否已被刚回传的缓存命中，绝不重发
                            if (g_cache.find(item) == g_cache.end()) {
                                batch.push_back(std::move(item));
                            }
                        }
                    }
                    if (!batch.empty()) {
                        std::string rid = std::to_string(seq++);
                        uint32_t ep = g_scene_epoch.load(std::memory_order_relaxed);
                        std::string rpc = "{\"id\":\"" + rid +
                                          "\",\"method\":\"text.batchTranslate\",\"params\":{\"sceneEpoch\":" +
                                          std::to_string(ep) + ",\"texts\":[";
                        for (size_t i = 0; i < batch.size(); ++i) {
                            if (i > 0) rpc += ",";
                            rpc += "\"" + escape_json(batch[i]) + "\"";
                        }
                        rpc += "]}}";
                        if (!ws_send_text(s, rpc)) {
                            conn_ok = false;
                            break;
                        }
                        in_flight.emplace(std::move(rid), std::move(batch));
                    }
                } else {
                    // 空闲或满 3 路在途时用 select 等 15ms，有回包立即唤醒处理
                    if (ws_has_data(s, 15)) {
                        std::string incoming;
                        if (!ws_recv_text(s, incoming)) {
                            conn_ok = false;
                            break;
                        }
                        handle_ws_msg(incoming);
                    }
                }
            }
            closesocket(s);
            for (int i = 0; i < 15 && g_running.load(); ++i) Sleep(100);
        }
        WSACleanup();
        return 0;
    }

    DWORD WINAPI worker_thread_proc(LPVOID) {
        g_exe_dir_w = get_exe_dir_w();
        g_host_acp = GetACP();
        {
            int acpLen = WideCharToMultiByte(g_host_acp, 0, g_exe_dir_w.c_str(), (int)g_exe_dir_w.size(), nullptr, 0, nullptr, nullptr);
            if (acpLen > 0) {
                g_exe_dir_acp.assign((size_t)acpLen, '\0');
                WideCharToMultiByte(g_host_acp, 0, g_exe_dir_w.c_str(), (int)g_exe_dir_w.size(), &g_exe_dir_acp[0], acpLen, nullptr, nullptr);
            }
        }
        if (GetFileAttributesW((g_exe_dir_w + L"\\.tcnext\\debug_enabled").c_str()) != INVALID_FILE_ATTRIBUTES) {
            g_log_path_w = g_exe_dir_w + L"\\.tcnext\\native_hook.log";
        }
        hook_log("=== TCNativeHook worker started (pid=" + std::to_string(GetCurrentProcessId()) + ") ===");

        // 1. 先加载离线翻译字典，进入游戏首帧即刻命中缓存
        load_offline_dict_w(g_exe_dir_w);

        // 2. 优先检测 WOLF RPG Editor（避免白等 4 秒 RGSS 探测，启动毫秒级挂钩）
        if (detect_wolf_rpg_dir(g_exe_dir_w)) {
            g_is_wolf.store(true, std::memory_order_relaxed);
            g_engine_tag = "wolf_rpg";
            hook_log("Detected WOLF RPG Editor directory; installing Wolf IAT hooks + Save isolation");
            seed_wolf_save_isolation(g_exe_dir_w);
            install_safe_gdi_iat_hooks(true);
            g_ws_thread = CreateThread(nullptr, 0, ws_thread_proc, nullptr, 0, nullptr);
            return 0;
        }

        // 3. 探测是否加载了 RGSS*.dll（RPG Maker XP / VX / VX Ace）
        HMODULE hRgss = nullptr;
        std::string rgssName;
        for (int attempt = 0; attempt < 40 && g_running.load(); ++attempt) {
            if (find_rgss_module(hRgss, rgssName)) break;
            Sleep(100);
        }

        if (hRgss) {
            g_engine_tag = rgssName;
            g_rgss_eval = reinterpret_cast<FnRGSSEval>(GetProcAddress(hRgss, "RGSSEval"));
            g_rgss_err_msg = reinterpret_cast<FnRGSSErrorMessage>(GetProcAddress(hRgss, "RGSSErrorMessage"));
            char addrBuf[128];
            snprintf(
                addrBuf,
                sizeof(addrBuf),
                "Detected RGSS module=%s base=%p RGSSEval=%p RGSSErrorMessage=%p",
                rgssName.c_str(),
                (void*)hRgss,
                (void*)g_rgss_eval,
                (void*)g_rgss_err_msg
            );
            hook_log(addrBuf);

            // 立刻启动 WS 同步线程
            g_ws_thread = CreateThread(nullptr, 0, ws_thread_proc, nullptr, 0, nullptr);

            // 等待 RGSS 主窗口创建并通过 WndProc 子类化在主线程安全执行 RGSSEval
            for (int w = 0; w < 100 && g_running.load() && !g_ruby_injected.load(); ++w) {
                HWND hwnd = find_game_window();
                if (hwnd) {
                    g_game_hwnd = hwnd;
                    g_orig_wndproc = reinterpret_cast<WNDPROC>(
                        SetWindowLongPtrW(hwnd, GWLP_WNDPROC, reinterpret_cast<LONG_PTR>(Hook_GameWndProc))
                    );
                    char wbuf[128];
                    snprintf(wbuf, sizeof(wbuf), "Subclassed HWND=%p origWndProc=%p, posting WM_TC_INJECT_RUBY",
                             (void*)hwnd, (void*)g_orig_wndproc);
                    hook_log(wbuf);
                    PostMessageW(hwnd, WM_TC_INJECT_RUBY, 0, 0);
                    // 等待主线程处理完成
                    for (int k = 0; k < 30 && !g_ruby_injected.load() && g_running.load(); ++k) {
                        Sleep(100);
                    }
                    break;
                }
                Sleep(100);
            }
            if (!g_ruby_injected.load()) {
                hook_log("WARN: game window not found or WM_TC_INJECT_RUBY not processed yet");
            }
        } else {
            // 非 RGSS 引擎（如 Kirikiri 2 / Z）使用带严格边界校验的 GDI IAT Hook
            hook_log("No RGSS*.dll detected; using safe GDI IAT hook mode");
            install_safe_gdi_iat_hooks(false);
            g_ws_thread = CreateThread(nullptr, 0, ws_thread_proc, nullptr, 0, nullptr);
        }
        return 0;
    }
}

// 供 RGSS Ruby Win32API 直接调用的高速翻译导出（需加 -Wl,--kill-at 去掉 @12 后缀）
extern "C" __declspec(dllexport) int __stdcall TC_TranslateUTF8(
    const char* src,
    char* outBuf,
    int outBufSize
) {
    if (!src || !outBuf || outBufSize <= 1) return 0;
    std::string orig(src);
    std::string tr;
    if (!lookup_or_queue_utf8(orig, tr)) return 0;
    int len = (int)tr.size();
    if (len >= outBufSize) len = outBufSize - 1;
    memcpy(outBuf, tr.data(), (size_t)len);
    outBuf[len] = '\0';
    return len;
}

extern "C" __declspec(dllexport) int __stdcall TC_LogFromRuby(const char* msg) {
    if (msg) {
        hook_log(std::string("[RUBY] ") + msg);
    }
    return 1;
}

extern "C" __declspec(dllexport) int __stdcall TC_GetCacheVersion() {
    return (int)g_cache_version.load(std::memory_order_relaxed);
}

// 场景切换时调用：递增场景代次，立刻淘汰旧场景积压（仅保留最新 2 条保证前后连贯不超出太多）
extern "C" __declspec(dllexport) int __stdcall TC_OnSceneChanged() {
    uint32_t ep = g_scene_epoch.fetch_add(1, std::memory_order_relaxed) + 1;
    size_t dropped = 0;
    {
        std::lock_guard<std::mutex> lk(g_mtx);
        while (g_pending_q.size() > 2) {
            std::string old = std::move(g_pending_q.back());
            g_pending_q.pop_back();
            g_pending_set.erase(old);
            ++dropped;
        }
    }
    if (dropped > 0) {
        hook_log("SceneChanged epoch=" + std::to_string(ep) + " evicted_stale=" + std::to_string(dropped));
    }
    return (int)ep;
}

// 供 RGSS 主线程安全拉取待执行的修改器指令 JSON（零阻塞，无指令时直接原子返回 0）
extern "C" __declspec(dllexport) int __stdcall TC_PopModCmd(char* outBuf, int outBufSize) {
    if (!outBuf || outBufSize <= 1) return 0;
    if (g_mod_cmd_pending.load(std::memory_order_relaxed) == 0) return 0;
    std::string cmd;
    {
        std::lock_guard<std::mutex> lk(g_mtx);
        if (g_mod_cmd_q.empty()) {
            g_mod_cmd_pending.store(0, std::memory_order_relaxed);
            return 0;
        }
        cmd = std::move(g_mod_cmd_q.front());
        g_mod_cmd_q.pop_front();
        g_mod_cmd_pending.store((uint32_t)g_mod_cmd_q.size(), std::memory_order_relaxed);
    }
    int len = (int)cmd.size();
    if (len >= outBufSize) len = outBufSize - 1;
    memcpy(outBuf, cmd.data(), (size_t)len);
    outBuf[len] = '\0';
    return len;
}

// 供 RGSS 主线程将 mod.snapshot / mod.notice JSON 推入 WS 异步回传队列
extern "C" __declspec(dllexport) int __stdcall TC_SendWsJson(const char* jsonStr) {
    if (!jsonStr || !jsonStr[0]) return 0;
    std::lock_guard<std::mutex> lk(g_mtx);
    if (g_ws_out_q.size() >= 32) g_ws_out_q.pop_front();
    g_ws_out_q.emplace_back(jsonStr);
    g_ws_out_pending.store((uint32_t)g_ws_out_q.size(), std::memory_order_relaxed);
    return 1;
}

BOOL APIENTRY DllMain(HMODULE hModule, DWORD ul_reason_for_call, LPVOID lpReserved) {
    if (ul_reason_for_call == DLL_PROCESS_ATTACH) {
        DisableThreadLibraryCalls(hModule);
        g_worker_thread = CreateThread(nullptr, 0, worker_thread_proc, nullptr, 0, nullptr);
    } else if (ul_reason_for_call == DLL_PROCESS_DETACH) {
        g_running.store(false);
        if (lpReserved == nullptr) {
            if (g_game_hwnd && g_orig_wndproc && IsWindow(g_game_hwnd)) {
                SetWindowLongPtrW(g_game_hwnd, GWLP_WNDPROC, reinterpret_cast<LONG_PTR>(g_orig_wndproc));
            }
            if (g_worker_thread) {
                WaitForSingleObject(g_worker_thread, 1500);
                CloseHandle(g_worker_thread);
                g_worker_thread = nullptr;
            }
            if (g_ws_thread) {
                WaitForSingleObject(g_ws_thread, 1500);
                CloseHandle(g_ws_thread);
                g_ws_thread = nullptr;
            }
        }
    }
    return TRUE;
}
