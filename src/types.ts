export type EngineKind =
  | "rpg_maker_mv"
  | "rpg_maker_mz"
  | "rpg_maker_packed"
  | "rpg_maker_xp"
  | "rpg_maker_vx"
  | "rpg_maker_vx_ace"
  | "unity_mono"
  | "unity_il2cpp"
  | "renpy_py2"
  | "renpy_py3"
  | "kirikiri_2"
  | "kirikiri_z"
  | "wolf_rpg"
  | "unknown";

export interface DetectedGame {
  exePath: string;
  gameDir: string;
  gameId: string;
  gameName: string;
  engine: EngineKind;
  arch: string;
  isPacked: boolean;
  hasExistingHook: boolean;
  conflicts: string[];
  warnings: string[];
  saveDir?: string | null;
}

export type ProviderKind = "openai_compatible" | "bing_free" | "google_free";

export interface LlmProfile {
  id: string;
  name: string;
  baseUrl: string;
  apiKey: string;
  model: string;
  systemPrompt: string;
  customPrompt?: string;
  temperature: number;
  batchSize: number;
  concurrency: number;
}

export interface TranslatorConfig {
  activeProvider: ProviderKind;
  activeLlmId: string;
  polishLlmId?: string;
  llmProfiles: LlmProfile[];
  sourceLang: string;
  targetLang: string;
  protectPlaceholders: boolean;
  zhConvert?: "none" | "s2t" | "t2s";
  polishStyle?: "light_novel" | "faithful" | "fantasy" | "wuxia";
  glossary: Record<string, string>;
}

export interface ProcessInfo {
  pid: number;
  name: string;
  title: string;
}

export type MemValueType = "i32" | "i64" | "f32" | "f64";

export interface MemMatch {
  address: string;
  value: string;
}

export interface MemScanResult {
  totalCount: number;
  preview: MemMatch[];
}

export interface TranslationEntry {
  source: string;
  translated: string;
  provider: string;
  cached: boolean;
  timestamp: string;
}

export interface WsStatusPayload {
  listening: boolean;
  port: number;
  authToken: string;
  connectedClient: string | null;
  connectedEngine: string | null;
}

export interface DisplayOptions {
  fontScale: number;
  customFont: string;
  wordWrap: boolean;
  hideErrors: boolean;
}

export interface ModActor {
  id: number;
  name: string;
  level: number;
  exp: number;
  hp: number;
  mhp: number;
  mp: number;
  mmp: number;
  atk: number;
  def: number;
  mat?: number;
  mdf?: number;
  agi?: number;
  luk?: number;
}

export interface ModSwitch {
  id: number;
  name: string;
  value: boolean;
}

export interface ModVariable {
  id: number;
  name: string;
  value: number;
}

export interface ModItem {
  id: number;
  name: string;
  count: number;
  kind?: "item" | "weapon" | "armor";
}

export interface ModMapInfo {
  id: number;
  name: string;
}

export interface ModCurrentMap {
  id: number;
  name: string;
  x: number;
  y: number;
}

export interface ModRuntimeStates {
  godMode: boolean;
  oneHitKill: boolean;
  through: boolean;
  noEncounter: boolean;
  speed: number;
  moveSpeed: number;
}

export interface ModSnapshot {
  ready?: boolean;
  sceneName?: string;
  inBattle?: boolean;
  gold: number;
  actors: ModActor[];
  switches: ModSwitch[];
  variables: ModVariable[];
  items: ModItem[];
  weapons?: ModItem[];
  armors?: ModItem[];
  maps?: ModMapInfo[];
  currentMap?: ModCurrentMap | null;
  states?: ModRuntimeStates;
}

export const ENGINE_LABELS: Record<EngineKind, string> = {
  rpg_maker_mv: "RPG Maker MV",
  rpg_maker_mz: "RPG Maker MZ",
  rpg_maker_packed: "RPG Maker (NW.js 封包)",
  rpg_maker_xp: "RPG Maker XP (RGSS1)",
  rpg_maker_vx: "RPG Maker VX (RGSS2)",
  rpg_maker_vx_ace: "RPG Maker VX Ace (RGSS3)",
  unity_mono: "Unity (Mono)",
  unity_il2cpp: "Unity (IL2CPP)",
  renpy_py2: "Ren'Py 7 (Python 2)",
  renpy_py3: "Ren'Py 8 (Python 3)",
  kirikiri_2: "Kirikiri 2 (吉里吉里)",
  kirikiri_z: "Kirikiri Z (吉里吉里 x64)",
  wolf_rpg: "WOLF RPG Editor",
  unknown: "未识别引擎",
};
