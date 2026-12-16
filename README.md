<div align="center">

<img src="./public/brand-icon.svg" alt="Trans Console Logo" width="80" height="80" />

<h1>Trans Console (TC-Next)</h1>

<p><strong>面向 Windows 平台的轻量级、零侵入多引擎游戏实时翻译与运行态修改控制台</strong></p>

<p>
  <a href="https://github.com/Deepseaon/TranslateConsole-Next/releases">
    <img src="https://img.shields.io/badge/Releases-Download-F38020?style=flat-square&logo=github&logoColor=white" alt="Releases" />
  </a>
  <img src="https://img.shields.io/badge/Platform-Windows%2010%20%2F%2011%20x64-0F172A?style=flat-square" alt="Platform" />
  <img src="https://img.shields.io/badge/Stack-Tauri%20v2%20%C2%B7%20Rust%20%C2%B7%20React-1E293B?style=flat-square" alt="Stack" />
  <img src="https://img.shields.io/badge/Engines-7%2B%20Supported-16A34A?style=flat-square" alt="Engines" />
  <img src="https://img.shields.io/badge/Deploy-3--File%20Portable-2563EB?style=flat-square" alt="Portable" />
</p>

<p>
  <a href="https://github.com/Deepseaon/TranslateConsole-Next/releases">下载发行版</a>
  &nbsp;&middot;&nbsp;
  <a href="#核心特性">核心特性</a>
  &nbsp;&middot;&nbsp;
  <a href="#引擎兼容矩阵">引擎兼容</a>
  &nbsp;&middot;&nbsp;
  <a href="#安装与运行">快速上手</a>
  &nbsp;&middot;&nbsp;
  <a href="#从源码构建">从源码构建</a>
</p>

<br />

<img src="./assets/banner.svg" alt="Trans Console Animated Banner" width="100%" />

</div>

<br />

## 核心特性

### 1. 多引擎自动识别与无损接入
- **拖放即识别**：将游戏主程序（如 `Game.exe`）拖入界面即可自动探测引擎类型、进程架构（x86/x64）、存档位置与潜在插件冲突。
- **一键启动并接入**：自动部署桥接插件或注入原生 Hook DLL，并自动绑定游戏进程与本地 WebSocket / HTTP 通信通道。
- **一键无损卸载还原**：所有挂载均保留原始备份（`*.tc_bak`），卸载时完整还原游戏目录，不破坏原游戏文件与本地已翻译词库。
- **独立子体便携运行**：挂载时自动在游戏目录生成独立便携环境与离线字典，兼顾脱机游玩体验。

### 2. 高速、可控的 AI 实时与全量翻译引擎
- **多翻译渠道支持**：
  - **OpenAI 兼容大模型**：支持 OpenAI、DeepSeek、Gemini（OpenAI 兼容）、Ollama 等任意兼容接口，支持自定义 Base URL、模型、温度、批量大小、并发度与自定义提示词。
  - **内置免费渠道**：支持 Bing Free 与 Google Free，零配置即开即用。
- **高吞吐低延迟翻译管线**：
  - **双模式翻译**：支持**整包静态/运行态全量扫描预翻译**与**运行期实时增量翻译**；已翻译词条持久化到 SQLite 本地数据库（按游戏独立隔离），命中缓存 0 延迟直返。
  - **上下文感知与画面优先**：携带前后对话上下文并支持多风格润色与繁简转换；自动保护游戏控制符/占位符（如 `\C[1]`、`\N[1]`、`\V[1]` 等）；玩家切换场景时自动淘汰过旧画面积压，优先翻译当前可见文本。
  - **实时起停控制**：顶部全局状态栏与翻译控制台均可一键切换 **启动 / 暂停 / 停止**（暂停时保留已缓存译文显示且不向模型发送新请求，停止时恢复原文输出并中止批量任务）。
- **轻量化分层 Agent 辅助**：
  - **AI 术语勘探**：自动抽样提取游戏高频专有名词（人名、地名、道具、技能）生成统一术语表。
  - **毫秒级译文质检 & 审校修复**：自动筛查残留假名、术语不统一、控制符异常与异常响应，并可一键定向修复。
- **词库精校与离线补丁**：支持实时新增流查看、单条人工精修热更新、JSON 词库导入导出以及离线汉化补丁生成。

### 3. 内置游戏修改器与内存扫描
- **RPG Maker 深度脚本修改器（XP / VX / VX Ace / MV / MZ / NW.js 封包）**：
  - **战斗与角色**：无敌模式（锁满血 + 免疫即死）、一击必杀、全队状态恢复、战斗秒胜（正常结算经验与掉落）、战斗强制逃跑；支持角色 `Lv / EXP / HP / MP / ATK / DEF / MAT / MDF / AGI / LUK` 修改与一键「全属性 +100」。
  - **物品与金币**：金币快捷预设与自定义写入，道具、武器、防具分类搜索与数量增减。
  - **开关与变量**：全局开关切换、变量列表行内直接修改、当前地图 `A/B/C/D` 独立开关一键全开/全关。
  - **探索与效率**：穿墙模式（切图保持生效）、地图免遇敌、角色移动速度调节、`1x–5x` 全局倍速、任意位置强制呼出存档界面、全地图搜索与坐标传送。
- **WOLF RPG 全局倍速与存档隔离**：内置单调缩放时钟支持 `1x–5x` 倍速，并自动将存档隔离至 `Save_TCNext` 防止污染原存档。
- **通用进程内存扫描器 & Cheat Table**：内置 `i32 / i64 / f32 / f64` 首次/精确/增减扫描、数值改写、常用地址收藏表，并支持一键拉起外部 Cheat Engine。

### 4. 字体渲染与运行辅助
- **防乱码与自定义字体注入**：支持一键向游戏部署自定义中文字体、调节字号缩放、自动换行与屏蔽非致命脚本弹窗；支持通过 Locale Emulator 转区启动。
- **双主题现代界面**：支持日间 / 夜间主题切换，布局清晰紧凑。
- **按需底层诊断控制台（Debug）**：默认关闭零开销；开启后可实时查看 Win32 注入状态、Hook 底层日志、通信状态并一键导出诊断报告。

---

## 引擎兼容矩阵

| 游戏引擎 | 实时翻译 | 全量扫描预翻译 | 引擎原生修改器 | 通用内存扫描 | 存档保护 |
| :--- | :---: | :---: | :---: | :---: | :---: |
| **RPG Maker MV / MZ** | ✅ | ✅ | ✅ 完整支持 | ✅ | ✅ 一键备份 |
| **RPG Maker NW.js 封包** | ✅ | ✅（无损封包注入） | ✅ 完整支持 | ✅ | ✅ 一键备份 |
| **RPG Maker XP / VX / VX Ace (RGSS1/2/3)** | ✅ | ✅（含 `.rgss3a` 解包） | ✅ 完整支持 | ✅ | ✅ 一键备份 |
| **WOLF RPG Editor (v2.x / v3.x)** | ✅（DxLib 内联 Hook） | ✅（未加密目录） | ⚡ 全局倍速 | ✅ | ✅ `Save_TCNext` 隔离 |
| **Unity (Mono / IL2CPP)** | ✅（BepInEx + XUAT） | — | ⚡ UnityExplorer | ✅ | — |
| **Ren'Py (Python 2 / 3)** | ✅ | ✅ | — | ✅ | ✅ 一键备份 |
| **Kirikiri 2 / Z (吉里吉里)** | ✅ | — | — | ✅ | — |

---

## 视觉概览

<p align="center">
  <img src="./assets/poster.jpg" alt="Trans Console Visual Overview" width="96%" />
</p>

---

## 安装与运行

### 绿色便携包（Windows 10 / 11 x64）
前往 [Releases](https://github.com/Deepseaon/TranslateConsole-Next/releases) 下载最新便携压缩包并解压至非系统受限目录，无需安装 Node.js 或 Python（依赖系统自带 Edge WebView2 运行时），包含以下 3 个核心文件即可运行：
- `tc-next.exe` — 主程序（内置前端界面、Hook DLL 与脚本桥接组件）
- `WebView2Loader.dll` — WebView2 运行时加载库
- `tc-inject32.exe` — 32 位游戏进程注入助手

所有配置与翻译数据库均自动保存在程序同级 `tc_data/` 目录中（完全脱离 C 盘系统目录）。

### 从源码构建

#### 1. 前端依赖与本地预览
```bash
npm install
npm run dev
```

#### 2. 完整桌面端构建（需 Rust 工具链）
```bash
npm run build
npx tauri build
```

#### 3. 重新编译原生 Hook（可选，MinGW-w64）
```bash
# 32 位 Hook DLL
i686-w64-mingw32-g++ -shared -O2 -static -static-libgcc -static-libstdc++ \
  plugins/native-hooks/TCNativeHook.cpp -o plugins/native-hooks/TCNativeHook32.dll \
  -lws2_32 -lwinmm -lgdi32 -luser32

# 64 位 Hook DLL
x86_64-w64-mingw32-g++ -shared -O2 -static -static-libgcc -static-libstdc++ \
  plugins/native-hooks/TCNativeHook.cpp -o plugins/native-hooks/TCNativeHook64.dll \
  -lws2_32 -lwinmm -lgdi32 -luser32
```

---

## 目录结构

```text
├── src/                        # React + TypeScript + Tailwind CSS v4 前端控制台
├── src-tauri/                  # Tauri v2 + Rust 后端（WS 服务、SQLite 缓存、引擎探测、翻译调度与内存扫描）
├── plugins/                    # 按引擎拆分的轻量级运行时桥接与 Hook 组件
│   ├── rpgmaker-mv-mz/         # RPG Maker MV / MZ / NW.js 桥接脚本
│   ├── native-hooks/           # RGSS / WOLF RPG / Kirikiri 32 & 64 位原生 Hook (C++)
│   ├── native-injector/        # 32 位进程注入助手 (C++)
│   ├── unity/                  # Unity Mono (BepInEx) 插件 (C#)
│   ├── unity-il2cpp/           # Unity IL2CPP (BepInEx 6) 插件 (C#)
│   └── renpy/                  # Ren'Py (Py2/Py3) 实时 Hook 脚本
└── assets/                     # README 展示素材
```

---

## 注意事项
- **安全备份**：修改剧情类游戏的全局开关、独立开关或传送到未解锁地图可能影响剧情分支，建议先使用内置「备份存档」功能。
- **隐私安全**：分发编译产物时，请勿打包包含个人 API Key 的 `tc_data/config.json`。
- **安全软件说明**：因包含针对 32/64 位游戏进程的 DLL 注入与内存读写模块，部分安全软件可能产生误报，请将程序目录加入白名单后使用。
