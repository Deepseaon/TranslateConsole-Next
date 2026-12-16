import { invoke } from "@tauri-apps/api/core";
import { listen, UnlistenFn } from "@tauri-apps/api/event";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { open } from "@tauri-apps/plugin-dialog";
import type {
  DetectedGame,
  EngineKind,
  MemScanResult,
  MemValueType,
  ModSnapshot,
  ProcessInfo,
  TranslationEntry,
  TranslatorConfig,
  WsStatusPayload,
} from "./types";

const isTauri = () =>
  typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;

export const DEFAULT_CONFIG: TranslatorConfig = {
  activeProvider: "openai_compatible",
  activeLlmId: "default-openai",
  llmProfiles: [
    {
      id: "default-openai",
      name: "OpenAI / DeepSeek / Ollama 兼容",
      baseUrl: "https://api.openai.com/v1",
      apiKey: "",
      model: "gpt-4o-mini",
      systemPrompt:
        "你是资深日本/欧美电子游戏本地化总监，精通 RPG、Galgame 与视觉小说的中文润色。\n请严格遵守以下规则：\n1. 严格按输入的 JSON 键名 1:1 对应输出合法 JSON 对象，禁止增删、合并或跳过任何键，禁止输出任何解释、译者注或 Markdown 代码块。\n2. 绝对原样保留所有形如 [[0]]、[[1]] 的控制符占位符，禁止翻译、删除、改写或破坏其编号顺序。\n3. 结合前文对话语境与相邻条目，保持人物称呼、人称代词、语气口癖前后一致；避免僵硬机翻腔。\n4. 若某条出现本批命中的专有名词术语表或用户附加设定，必须优先严格遵循。\n5. 菜单、技能、道具等短词条力求简短精准，适配游戏 UI 宽度；纯符号/代码原样保留。",
      customPrompt: "",
      temperature: 0.3,
      batchSize: 16,
      concurrency: 3,
    },
  ],
  sourceLang: "ja",
  targetLang: "zh-CN",
  protectPlaceholders: true,
  zhConvert: "none",
  polishStyle: "light_novel",
  glossary: {},
};

export async function pickGameExecutable(): Promise<string | null> {
  if (!isTauri()) {
    return "/Demo/RPGMakerMZ/Game.exe";
  }
  const selected = await open({
    multiple: false,
    filters: [{ name: "游戏主程序", extensions: ["exe", "app", "sh"] }],
  });
  return typeof selected === "string" ? selected : null;
}

export async function getWsStatus(): Promise<WsStatusPayload> {
  if (!isTauri()) {
    return {
      listening: true,
      port: 54321,
      authToken: "preview-token-local",
      connectedClient: null,
      connectedEngine: null,
    };
  }
  return invoke<WsStatusPayload>("get_ws_status");
}

export async function getConfig(): Promise<TranslatorConfig> {
  if (!isTauri()) return DEFAULT_CONFIG;
  return invoke<TranslatorConfig>("get_config");
}

export async function updateConfig(config: TranslatorConfig): Promise<void> {
  if (!isTauri()) return;
  return invoke("update_config", { config });
}

export async function testTranslation(sample: string): Promise<string> {
  if (!isTauri()) {
    return `[预览模式] 已收到测试文本: ${sample}`;
  }
  return invoke<string>("test_translation", { sample });
}

export async function detectGame(exePath: string): Promise<DetectedGame> {
  if (!isTauri()) {
    return {
      exePath,
      gameDir: "/Demo/RPGMakerMZ",
      gameId: "demo-mv-001",
      gameName: "DemoGame",
      engine: "rpg_maker_mz",
      arch: "x64",
      isPacked: false,
      hasExistingHook: false,
      conflicts: [],
      warnings: [],
      saveDir: "/Demo/RPGMakerMZ/save",
    };
  }
  return invoke<DetectedGame>("detect_game", { exePath });
}

export async function mountGameBridge(
  gameDir: string,
  engine: EngineKind,
  exePath?: string,
  arch?: string,
  includeUnityExplorer?: boolean
): Promise<string> {
  if (!isTauri()) return `${gameDir}/js/plugins/TCNextBridge.js`;
  return invoke<string>("mount_game_bridge", {
    gameDir,
    exePath: exePath ?? null,
    arch: arch ?? null,
    engine,
    includeUnityExplorer: includeUnityExplorer ?? false,
  });
}

export async function restoreGameBridge(
  gameDir: string,
  engine: EngineKind
): Promise<void> {
  if (!isTauri()) return;
  return invoke("restore_game_bridge", { gameDir, engine });
}

export async function sendModifierCommand(
  method: string,
  params: Record<string, unknown>
): Promise<void> {
  if (!isTauri()) return;
  return invoke("send_modifier_command", { method, params });
}

export async function exportDictionary(
  gameId: string,
  targetLang: string
): Promise<Record<string, string>> {
  if (!isTauri()) return {};
  return invoke<Record<string, string>>("export_dictionary", {
    gameId,
    targetLang,
  });
}

export async function importDictionary(
  gameId: string,
  targetLang: string,
  entries: Record<string, string>
): Promise<number> {
  if (!isTauri()) return Object.keys(entries).length;
  return invoke<number>("import_dictionary", {
    gameId,
    targetLang,
    entries,
  });
}

export async function updateCachedEntry(
  gameId: string,
  source: string,
  translated: string,
  targetLang: string
): Promise<void> {
  if (!isTauri()) return;
  return invoke("update_cached_entry", {
    gameId,
    source,
    translated,
    targetLang,
  });
}

export async function clearGameCache(gameId: string): Promise<number> {
  if (!isTauri()) return 0;
  return invoke<number>("clear_game_cache", { gameId });
}

export async function listProcesses(): Promise<ProcessInfo[]> {
  if (!isTauri()) return [];
  return invoke<ProcessInfo[]>("list_processes");
}

export async function injectDll(pid: number, dllPath: string): Promise<string> {
  if (!isTauri()) return "Preview mode";
  return invoke<string>("inject_dll", { pid, dllPath });
}

export async function backupSaves(saveDir: string): Promise<string> {
  if (!isTauri()) return `${saveDir}_backup`;
  return invoke<string>("backup_saves", { saveDir });
}

export interface ScanSummary {
  texts: string[];
  total: number;
  cachedCount: number;
  missingCount: number;
  source: string;
}

export interface PretranslateSummary {
  done: number;
  total: number;
  failed: number;
  cancelled: boolean;
}

export interface PretranslateProgress {
  done: number;
  total: number;
  failed?: number;
  sample?: string;
}

export async function scanStaticTexts(
  gameDir: string,
  exePath?: string,
  engine?: EngineKind,
  gameId?: string
): Promise<ScanSummary> {
  if (!isTauri()) {
    return { texts: [], total: 0, cachedCount: 0, missingCount: 0, source: "static" };
  }
  return invoke<ScanSummary>("scan_static_texts", {
    gameDir,
    exePath: exePath ?? null,
    engine: engine ?? null,
    gameId: gameId ?? null,
  });
}

export async function pretranslateStaticTexts(
  gameId: string,
  texts: string[]
): Promise<PretranslateSummary> {
  if (!isTauri()) {
    return { done: texts.length, total: texts.length, failed: 0, cancelled: false };
  }
  return invoke<PretranslateSummary>("pretranslate_static_texts", { gameId, texts });
}

export async function cancelPretranslate(): Promise<void> {
  if (!isTauri()) return;
  return invoke("cancel_pretranslate");
}

export async function memScanFirst(
  pid: number,
  valueType: MemValueType,
  value: string
): Promise<MemScanResult> {
  if (!isTauri()) return { totalCount: 0, preview: [] };
  return invoke<MemScanResult>("mem_scan_first", { pid, valueType, value });
}

export async function memScanNext(
  mode: "exact" | "increased" | "decreased",
  value: string
): Promise<MemScanResult> {
  if (!isTauri()) return { totalCount: 0, preview: [] };
  return invoke<MemScanResult>("mem_scan_next", { mode, value });
}

export async function memWriteValue(
  address: string,
  value: string
): Promise<void> {
  if (!isTauri()) return;
  return invoke("mem_write", { address, value });
}

export async function launchExternalCe(cePath: string): Promise<void> {
  if (!isTauri()) return;
  return invoke("launch_ce", { cePath });
}

export async function exportOfflinePatch(
  gameDir: string,
  gameId: string,
  engine: EngineKind
): Promise<[number, string]> {
  if (!isTauri()) return [0, `${gameDir}/js/plugins/tc_next_dict.json`];
  return invoke<[number, string]>("export_offline_patch", {
    gameDir,
    gameId,
    engine,
  });
}

export async function openFolder(path: string): Promise<void> {
  if (!isTauri()) return;
  return invoke("open_folder", { path });
}

export async function getAppDataPath(): Promise<string> {
  if (!isTauri()) return "./app_data";
  return invoke<string>("get_app_data_path");
}

export interface DebugLogEntry {
  id: number;
  timestamp: string;
  level: string;
  category: string;
  message: string;
}

export async function getDebugLogs(): Promise<DebugLogEntry[]> {
  if (!isTauri()) return [];
  return invoke<DebugLogEntry[]>("get_debug_logs");
}

export async function clearDebugLogs(): Promise<void> {
  if (!isTauri()) return;
  return invoke("clear_debug_logs");
}

export async function getDebugEnabled(): Promise<boolean> {
  if (!isTauri()) return false;
  return invoke<boolean>("get_debug_enabled");
}

export async function setDebugEnabled(
  enabled: boolean,
  gameDir?: string | null
): Promise<boolean> {
  if (!isTauri()) return enabled;
  return invoke<boolean>("set_debug_enabled", {
    enabled,
    gameDir: gameDir ?? null,
  });
}

export async function logFrontendError(message: string): Promise<void> {
  if (!isTauri()) return;
  return invoke("log_frontend_error", { message });
}

export interface GlossaryExtractResult {
  glossary: Record<string, string>;
  notes: string;
  candidateCount: number;
}

export interface AuditIssue {
  source: string;
  translated: string;
  kind: string;
  detail: string;
}

export interface AuditSummary {
  totalChecked: number;
  totalIssues: number;
  kanaCount: number;
  glossaryCount: number;
  placeholderCount: number;
  refusalCount: number;
  issues: AuditIssue[];
}

export async function agentExtractGlossary(
  gameId: string,
  texts: string[]
): Promise<GlossaryExtractResult> {
  if (!isTauri()) return { glossary: {}, notes: "", candidateCount: 0 };
  return invoke<GlossaryExtractResult>("agent_extract_glossary", { gameId, texts });
}

export async function agentAuditCache(gameId: string): Promise<AuditSummary> {
  if (!isTauri()) {
    return {
      totalChecked: 0,
      totalIssues: 0,
      kanaCount: 0,
      glossaryCount: 0,
      placeholderCount: 0,
      refusalCount: 0,
      issues: [],
    };
  }
  return invoke<AuditSummary>("agent_audit_cache", { gameId });
}

export interface AuditFixResult {
  fixed: number;
  cancelled: boolean;
}

export interface PolishSummary {
  polished: number;
  total: number;
  cancelled: boolean;
  modelUsed: string;
}

export interface PolishProgress {
  done: number;
  total: number;
  polished: number;
}

export async function fetchLlmModels(
  baseUrl: string,
  apiKey: string
): Promise<string[]> {
  if (!isTauri()) return ["gpt-4o-mini", "deepseek-chat", "gemini-2.5-flash"];
  return invoke<string[]>("fetch_llm_models", { baseUrl, apiKey });
}

export async function cancelAgentTask(): Promise<void> {
  if (!isTauri()) return;
  return invoke("cancel_agent_task");
}

export async function agentFixAudited(
  gameId: string,
  issues: AuditIssue[]
): Promise<AuditFixResult> {
  if (!isTauri()) return { fixed: 0, cancelled: false };
  return invoke<AuditFixResult>("agent_fix_audited", { gameId, issues });
}

export async function agentPolishCache(
  gameId: string,
  maxEntries?: number
): Promise<PolishSummary> {
  if (!isTauri()) {
    return { polished: 0, total: 0, cancelled: false, modelUsed: "preview" };
  }
  return invoke<PolishSummary>("agent_polish_cache", {
    gameId,
    maxEntries: maxEntries ?? null,
  });
}

export async function getDiagnosticReport(
  gameDir?: string | null,
  engineLabel?: string | null,
  trackedPid?: number | null
): Promise<string> {
  if (!isTauri()) return "Preview mode: no Tauri backend.";
  return invoke<string>("get_diagnostic_report", {
    gameDir: gameDir ?? null,
    engineLabel: engineLabel ?? null,
    trackedPid: trackedPid ?? null,
  });
}

export async function getSubbodyHostExe(): Promise<string | null> {
  if (!isTauri()) return null;
  return invoke<string | null>("get_subbody_host_exe");
}

export async function pickFontFile(): Promise<string | null> {
  if (!isTauri()) return "/Demo/custom_font.ttf";
  const selected = await open({
    multiple: false,
    filters: [{ name: "字体文件", extensions: ["ttf", "otf", "ttc", "woff2"] }],
  });
  return typeof selected === "string" ? selected : null;
}

export async function deployGameFont(
  gameDir: string,
  engine: EngineKind,
  fontPath: string
): Promise<string> {
  if (!isTauri()) return `${gameDir}/fonts/tc_custom_font.ttf`;
  return invoke<string>("deploy_game_font", { gameDir, engine, fontPath });
}

export async function launchWithLocale(
  exePath: string,
  leProcPath?: string
): Promise<string> {
  if (!isTauri()) return `LE 启动预览: ${exePath}`;
  return invoke<string>("launch_with_locale", {
    exePath,
    leProcPath: leProcPath ?? null,
  });
}

export async function launchAndTrackGame(exePath: string): Promise<number> {
  if (!isTauri()) return 12345;
  return invoke<number>("launch_and_track_game", { exePath });
}

export async function subscribeDragDrop(
  onDropPath: (path: string) => void
): Promise<() => void> {
  if (!isTauri()) return () => {};
  const unlisten = await getCurrentWebview().onDragDropEvent((event) => {
    if (event.payload.type === "drop" && event.payload.paths.length > 0) {
      onDropPath(event.payload.paths[0]);
    }
  });
  return unlisten;
}

export type LiveTranslateMode = "running" | "paused" | "stopped";

export async function getLiveTranslateMode(): Promise<LiveTranslateMode> {
  if (!isTauri()) return "running";
  const m = await invoke<string>("get_live_translate_mode");
  return m === "paused" || m === "stopped" ? m : "running";
}

export async function setLiveTranslateMode(
  mode: LiveTranslateMode
): Promise<LiveTranslateMode> {
  if (!isTauri()) return mode;
  const m = await invoke<string>("set_live_translate_mode", { mode });
  return m === "paused" || m === "stopped" ? m : "running";
}

export async function subscribeEvents(handlers: {
  onWsStatus: (s: WsStatusPayload) => void;
  onTranslation: (e: TranslationEntry) => void;
  onTranslationBatch?: (items: TranslationEntry[]) => void;
  onError: (msg: string) => void;
  onModSnapshot?: (snap: ModSnapshot) => void;
  onModNotice?: (notice: { kind?: string; message?: string }) => void;
  onLiveMode?: (mode: LiveTranslateMode) => void;
  onPretranslateProgress?: (p: PretranslateProgress) => void;
  onPolishProgress?: (p: PolishProgress) => void;
  onDebugLog?: (entry: DebugLogEntry) => void;
}): Promise<() => void> {
  if (!isTauri()) return () => {};
  const unlisteners: UnlistenFn[] = [];
  unlisteners.push(
    await listen<WsStatusPayload>("ws:status", (ev) =>
      handlers.onWsStatus(ev.payload)
    )
  );
  unlisteners.push(
    await listen<TranslationEntry>("translation:entry", (ev) =>
      handlers.onTranslation(ev.payload)
    )
  );
  if (handlers.onTranslationBatch) {
    const bcb = handlers.onTranslationBatch;
    unlisteners.push(
      await listen<TranslationEntry[]>("translation:batch", (ev) =>
        bcb(ev.payload)
      )
    );
  }
  unlisteners.push(
    await listen<string>("translation:error", (ev) =>
      handlers.onError(ev.payload)
    )
  );
  if (handlers.onModSnapshot) {
    const cb = handlers.onModSnapshot;
    unlisteners.push(
      await listen<ModSnapshot>("mod:snapshot", (ev) => cb(ev.payload))
    );
  }
  if (handlers.onModNotice) {
    const ncb = handlers.onModNotice;
    unlisteners.push(
      await listen<{ kind?: string; message?: string }>("mod:notice", (ev) =>
        ncb(ev.payload)
      )
    );
  }
  if (handlers.onLiveMode) {
    const lcb = handlers.onLiveMode;
    unlisteners.push(
      await listen<string>("translation:liveMode", (ev) => {
        const m = ev.payload === "paused" || ev.payload === "stopped" ? ev.payload : "running";
        lcb(m);
      })
    );
  }
  if (handlers.onPretranslateProgress) {
    const pcb = handlers.onPretranslateProgress;
    unlisteners.push(
      await listen<PretranslateProgress>(
        "pretranslate:progress",
        (ev) => pcb(ev.payload)
      )
    );
  }
  if (handlers.onPolishProgress) {
    const pp = handlers.onPolishProgress;
    unlisteners.push(
      await listen<PolishProgress>("agent:polishProgress", (ev) =>
        pp(ev.payload)
      )
    );
  }
  if (handlers.onDebugLog) {
    const dcb = handlers.onDebugLog;
    unlisteners.push(
      await listen<DebugLogEntry>("debug:log", (ev) => dcb(ev.payload))
    );
  }
  return () => unlisteners.forEach((fn) => fn());
}
