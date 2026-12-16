import React, { useEffect, useState } from "react";
import {
  AlertTriangle,
  Archive,
  Bug,
  CheckCircle2,
  Cpu,
  FolderOpen,
  Gamepad2,
  Moon,
  Pause,
  Play,
  Settings2,
  Square,
  Sun,
  Terminal,
} from "lucide-react";
import { BrandLogo } from "./components/BrandLogo";
import {
  agentAuditCache,
  agentExtractGlossary,
  agentFixAudited,
  agentPolishCache,
  AuditSummary,
  backupSaves,
  cancelAgentTask,
  cancelPretranslate,
  clearDebugLogs,
  clearGameCache,
  DebugLogEntry,
  DEFAULT_CONFIG,
  deployGameFont,
  detectGame,
  exportDictionary,
  exportOfflinePatch,
  getAppDataPath,
  getConfig,
  getDebugEnabled,
  getDebugLogs,
  getDiagnosticReport,
  getLiveTranslateMode,
  getSubbodyHostExe,
  getWsStatus,
  importDictionary,
  injectDll,
  launchAndTrackGame,
  launchWithLocale,
  listProcesses,
  LiveTranslateMode,
  logFrontendError,
  mountGameBridge,
  openFolder,
  pickFontFile,
  pickGameExecutable,
  PolishProgress,
  PretranslateProgress,
  pretranslateStaticTexts,
  restoreGameBridge,
  ScanSummary,
  scanStaticTexts,
  sendModifierCommand,
  setDebugEnabled,
  setLiveTranslateMode,
  subscribeDragDrop,
  subscribeEvents,
  testTranslation,
  updateCachedEntry,
  updateConfig,
} from "./bridge";
import { DebugView } from "./components/DebugView";
import { LauncherView } from "./components/LauncherView";
import { ModifierView } from "./components/ModifierView";
import { SettingsView } from "./components/SettingsView";
import { TranslatorView } from "./components/TranslatorView";
import {
  DetectedGame,
  DisplayOptions,
  ENGINE_LABELS,
  EngineKind,
  ModSnapshot,
  TranslationEntry,
  TranslatorConfig,
  WsStatusPayload,
} from "./types";

type NavTab = "launcher" | "translator" | "modifier" | "settings" | "debug";

interface ToastItem {
  id: number;
  kind: "info" | "success" | "warn" | "error";
  text: string;
}

const RECENT_GAMES_KEY = "tc_next_recent_games";
const DISPLAY_OPTS_KEY = "tc_next_display_opts";
const THEME_KEY = "tc_next_theme";

export default function App() {
  const [tab, setTab] = useState<NavTab>("launcher");
  const [theme, setTheme] = useState<"dark" | "light">(() => {
    try {
      const saved = localStorage.getItem(THEME_KEY);
      return saved === "light" ? "light" : "dark";
    } catch {
      return "dark";
    }
  });

  useEffect(() => {
    document.documentElement.setAttribute("data-theme", theme);
    try {
      localStorage.setItem(THEME_KEY, theme);
    } catch {
      // ignore
    }
  }, [theme]);
  const [wsStatus, setWsStatus] = useState<WsStatusPayload>({
    listening: false,
    port: 0,
    authToken: "",
    connectedClient: null,
    connectedEngine: null,
  });
  const [config, setConfig] = useState<TranslatorConfig>(DEFAULT_CONFIG);
  const [game, setGame] = useState<DetectedGame | null>(null);
  const [recentGames, setRecentGames] = useState<DetectedGame[]>(() => {
    try {
      const raw = localStorage.getItem(RECENT_GAMES_KEY);
      return raw ? JSON.parse(raw) : [];
    } catch {
      return [];
    }
  });
  const [exeInput, setExeInput] = useState("");
  const [trackedPid, setTrackedPid] = useState<number | null>(null);
  const [entries, setEntries] = useState<TranslationEntry[]>([]);
  const [liveEntries, setLiveEntries] = useState<TranslationEntry[]>([]);
  const [totalCachedCount, setTotalCachedCount] = useState<number>(0);
  const [snapshot, setSnapshot] = useState<ModSnapshot | null>(null);
  const [scanSummary, setScanSummary] = useState<ScanSummary | null>(null);
  const [scanning, setScanning] = useState(false);
  const [pretranslateProgress, setPretranslateProgress] =
    useState<PretranslateProgress | null>(null);
  const [pretranslateStartedAt, setPretranslateStartedAt] = useState<number | null>(null);
  const [extractingGlossary, setExtractingGlossary] = useState(false);
  const [auditSummary, setAuditSummary] = useState<AuditSummary | null>(null);
  const [fixingAudit, setFixingAudit] = useState(false);
  const [polishing, setPolishing] = useState(false);
  const [polishProgress, setPolishProgress] = useState<PolishProgress | null>(null);
  const [displayOpts, setDisplayOpts] = useState<DisplayOptions>(() => {
    try {
      const raw = localStorage.getItem(DISPLAY_OPTS_KEY);
      if (raw) return JSON.parse(raw);
    } catch {
      // ignore
    }
    return {
      fontScale: 100,
      customFont: "",
      wordWrap: true,
      hideErrors: false,
    };
  });
  const [toasts, setToasts] = useState<ToastItem[]>([]);
  const [confirmMountOpen, setConfirmMountOpen] = useState(false);
  const [includeUnityExplorer, setIncludeUnityExplorer] = useState(true);
  const [lastTranslationError, setLastTranslationError] = useState<string | null>(null);
  const [debugEnabled, setDebugEnabledState] = useState(false);
  const [debugLogs, setDebugLogs] = useState<DebugLogEntry[]>([]);
  const [liveMode, setLiveMode] = useState<LiveTranslateMode>("running");

  const loadCachedEntriesForGame = async (gid: string, targetLang: string) => {
    try {
      const dict = await exportDictionary(gid, targetLang);
      const pairs = Object.entries(dict);
      setTotalCachedCount(pairs.length);
      const loaded: TranslationEntry[] = pairs.slice(0, 3000).map(([source, translated]) => ({
        source,
        translated,
        provider: "SQLiteCache",
        cached: true,
        timestamp: "已缓存",
      }));
      setEntries(loaded);
    } catch {
      // ignore if cache empty
    }
  };

  useEffect(() => {
    setScanSummary(null);
    setLiveEntries([]);
    setAuditSummary(null);
    if (game?.gameId) {
      loadCachedEntriesForGame(game.gameId, config.targetLang);
    } else {
      setEntries([]);
      setTotalCachedCount(0);
    }
  }, [game?.gameId, config.targetLang]);

  const pushToast = (kind: ToastItem["kind"], text: string) => {
    const id = Date.now() + Math.floor(Math.random() * 1000);
    setToasts((prev) => [...prev.slice(-3), { id, kind, text }]);
    setTimeout(() => {
      setToasts((prev) => prev.filter((t) => t.id !== id));
    }, 4200);
  };

  const rememberGame = (detected: DetectedGame) => {
    setRecentGames((prev) => {
      const next = [
        detected,
        ...prev.filter((g) => g.gameId !== detected.gameId),
      ].slice(0, 12);
      try {
        localStorage.setItem(RECENT_GAMES_KEY, JSON.stringify(next));
      } catch {
        // ignore storage quota errors
      }
      return next;
    });
  };

  useEffect(() => {
    getWsStatus().then(setWsStatus).catch(() => {});
    getConfig().then(setConfig).catch(() => {});
    getDebugEnabled().then(setDebugEnabledState).catch(() => {});
    getDebugLogs().then(setDebugLogs).catch(() => {});
    getLiveTranslateMode().then(setLiveMode).catch(() => {});
    // 若以独立子体 (.tcnext/tc-next.exe) 打开，自动识别并载入宿主游戏与历史译文缓存
    getSubbodyHostExe()
      .then(async (hostExe) => {
        if (!hostExe) return;
        setExeInput(hostExe);
        const detected = await detectGame(hostExe);
        setGame(detected);
        rememberGame(detected);
      })
      .catch(() => {});
    let cleanup = () => {};
    let cleanupDrop = () => {};
    subscribeEvents({
      onWsStatus: (status) => {
        setWsStatus(status);
        if (status.connectedClient) {
          sendModifierCommand(
            "render.setDisplayOptions",
            displayOpts as unknown as Record<string, unknown>
          ).catch(() => {});
        }
      },
      onTranslation: (entry) => {
        setLastTranslationError(null);
        if (!entry.cached) {
          setLiveEntries((prev) =>
            [entry, ...prev.filter((x) => x.source !== entry.source)].slice(0, 500)
          );
          setTotalCachedCount((c) => c + 1);
        }
        setEntries((prev) =>
          [entry, ...prev.filter((x) => x.source !== entry.source)].slice(0, 3000)
        );
      },
      onTranslationBatch: (batch) => {
        if (!batch || batch.length === 0) return;
        setLastTranslationError(null);
        const freshReversed = [...batch].reverse();
        const freshKeys = new Set(freshReversed.map((x) => x.source));
        setLiveEntries((prev) =>
          [...freshReversed, ...prev.filter((x) => !freshKeys.has(x.source))].slice(0, 500)
        );
        setTotalCachedCount((c) => c + freshReversed.length);
      },
      onError: (msg) => {
        setLastTranslationError(msg);
        pushToast("error", msg);
      },
      onModSnapshot: (snap) => {
        setSnapshot(snap);
      },
      onModNotice: (notice) => {
        if (notice?.message) {
          const kind =
            notice.kind === "error"
              ? "error"
              : notice.kind === "warn"
              ? "warn"
              : notice.kind === "success"
              ? "success"
              : "info";
          pushToast(kind, notice.message);
        }
      },
      onLiveMode: (m) => {
        setLiveMode(m);
      },
      onPretranslateProgress: (p) => setPretranslateProgress(p),
      onPolishProgress: (p) => setPolishProgress(p),
      onDebugLog: (entry) => {
        setDebugLogs((prev) => [...prev.slice(-599), entry]);
      },
    }).then((fn) => {
      cleanup = fn;
    });
    subscribeDragDrop(async (droppedPath) => {
      setTab("launcher");
      setExeInput(droppedPath);
      try {
        const detected = await detectGame(droppedPath);
        setGame(detected);
        rememberGame(detected);
        pushToast("info", `已拖放识别：${ENGINE_LABELS[detected.engine]}`);
      } catch (err) {
        pushToast("error", String(err));
      }
    }).then((fn) => {
      cleanupDrop = fn;
    });
    const onWinErr = (ev: ErrorEvent) => {
      logFrontendError(`window.onerror: ${ev.message} (${ev.filename}:${ev.lineno}:${ev.colno})`).catch(() => {});
    };
    const onRej = (ev: PromiseRejectionEvent) => {
      logFrontendError(`unhandledrejection: ${String(ev.reason)}`).catch(() => {});
    };
    window.addEventListener("error", onWinErr);
    window.addEventListener("unhandledrejection", onRej);
    return () => {
      window.removeEventListener("error", onWinErr);
      window.removeEventListener("unhandledrejection", onRej);
      cleanup();
      cleanupDrop();
    };
  }, []);

  useEffect(() => {
    if (tab === "modifier" && wsStatus.connectedClient) {
      sendModifierCommand("mod.getSnapshot", {}).catch(() => {});
    }
  }, [tab, wsStatus.connectedClient]);

  const handleBrowse = async () => {
    const picked = await pickGameExecutable();
    if (!picked) return;
    setExeInput(picked);
    try {
      const detected = await detectGame(picked);
      setGame(detected);
      rememberGame(detected);
      pushToast("info", `已识别引擎：${ENGINE_LABELS[detected.engine]}`);
    } catch (e) {
      pushToast("error", String(e));
    }
  };

  const handleManualDetect = async () => {
    if (!exeInput.trim()) return;
    try {
      const detected = await detectGame(exeInput.trim());
      setGame(detected);
      rememberGame(detected);
      pushToast("info", `已识别引擎：${ENGINE_LABELS[detected.engine]}`);
    } catch (e) {
      pushToast("error", String(e));
    }
  };

  const handleMountConfirmed = async () => {
    if (!game) return;
    setConfirmMountOpen(false);
    try {
      const path = await mountGameBridge(
        game.gameDir,
        game.engine,
        game.exePath,
        game.arch,
        includeUnityExplorer
      );
      const updated = { ...game, hasExistingHook: true };
      setGame(updated);
      rememberGame(updated);
      pushToast("success", `桥接挂载/部署成功：${path}`);
    } catch (e) {
      pushToast("error", String(e));
    }
  };

  const handleRestore = async () => {
    if (!game) return;
    try {
      await restoreGameBridge(game.gameDir, game.engine);
      const updated = { ...game, hasExistingHook: false };
      setGame(updated);
      rememberGame(updated);
      pushToast("success", "已无损还原游戏原始配置并移除桥接插件");
    } catch (e) {
      pushToast("error", String(e));
    }
  };

  const handleUpdateDisplayOpts = async (next: DisplayOptions) => {
    setDisplayOpts(next);
    try {
      localStorage.setItem(DISPLAY_OPTS_KEY, JSON.stringify(next));
    } catch {
      // ignore
    }
    if (wsStatus.connectedClient) {
      try {
        await sendModifierCommand(
          "render.setDisplayOptions",
          next as unknown as Record<string, unknown>
        );
      } catch {
        // ignore if not connected
      }
    }
  };

  const handleSaveConfig = async (next: TranslatorConfig, silent = false) => {
    setConfig(next);
    try {
      await updateConfig(next);
      if (!silent) {
        pushToast("success", "翻译引擎与模型配置已保存");
      }
    } catch (e) {
      pushToast("error", String(e));
    }
  };

  const handleTestTranslate = async (sample: string): Promise<string> => {
    try {
      await updateConfig(config);
      const res = await testTranslation(sample);
      pushToast("success", "测试翻译成功");
      return res;
    } catch (e) {
      pushToast("error", String(e));
      return `测试失败: ${String(e)}`;
    }
  };

  const handleExportDict = async () => {
    const gid = game?.gameId || "default";
    const data = await exportDictionary(gid, config.targetLang);
    const blob = new Blob([JSON.stringify(data, null, 2)], {
      type: "application/json",
    });
    const url = URL.createObjectURL(blob);
    const a = document.createElement("a");
    a.href = url;
    a.download = `tc-next-${gid}-${config.targetLang}.json`;
    a.click();
    URL.revokeObjectURL(url);
    pushToast("success", `已导出 ${Object.keys(data).length} 条译文缓存`);
  };

  const handleImportDict = (ev: React.ChangeEvent<HTMLInputElement>) => {
    const file = ev.target.files?.[0];
    if (!file) return;
    const reader = new FileReader();
    reader.onload = async () => {
      try {
        const parsed = JSON.parse(String(reader.result || "{}"));
        const gid = game?.gameId || "default";
        const count = await importDictionary(gid, config.targetLang, parsed);
        await loadCachedEntriesForGame(gid, config.targetLang);
        pushToast("success", `已导入 ${count} 条人工精修译文`);
      } catch (err) {
        pushToast("error", `导入 JSON 失败: ${err}`);
      }
    };
    reader.readAsText(file);
    ev.target.value = "";
  };

  const handleClearCache = async () => {
    const gid = game?.gameId || "default";
    try {
      const removed = await clearGameCache(gid);
      setEntries([]);
      setLiveEntries([]);
      setTotalCachedCount(0);
      pushToast("info", `已清空 ${removed} 条本地译文缓存`);
    } catch (e) {
      pushToast("error", String(e));
    }
  };

  const handleEditTranslation = async (
    source: string,
    newTranslated: string
  ) => {
    const gid = game?.gameId || "default";
    try {
      await updateCachedEntry(gid, source, newTranslated, config.targetLang);
      const patchEntry = (prev: TranslationEntry[]) =>
        prev.map((e) =>
          e.source === source
            ? { ...e, translated: newTranslated, provider: "ManualEdit" }
            : e
        );
      setEntries(patchEntry);
      setLiveEntries(patchEntry);
      pushToast("success", "译文已精修并同步至缓存与游戏");
    } catch (e) {
      pushToast("error", String(e));
    }
  };

  const handleLaunchAndAttach = async () => {
    if (!game) return;
    try {
      const nativeEngines = [
        "rpg_maker_xp",
        "rpg_maker_vx",
        "rpg_maker_vx_ace",
        "kirikiri_2",
        "kirikiri_z",
        "wolf_rpg",
      ];
      if (game.engine === "rpg_maker_packed") {
        const mounted = await mountGameBridge(
          game.gameDir,
          game.engine,
          game.exePath,
          game.arch
        );
        const updated = { ...game, hasExistingHook: true };
        setGame(updated);
        rememberGame(updated);
        if (mounted.startsWith("CDP_LAUNCHED:")) {
          pushToast("success", mounted.replace("CDP_LAUNCHED:", "").trim());
          return;
        }
        const pid = await launchAndTrackGame(game.exePath);
        setTrackedPid(pid);
        pushToast("success", `已完成封包插件注入并启动游戏 (PID: ${pid})`);
        return;
      }

      const mountedPath = await mountGameBridge(
        game.gameDir,
        game.engine,
        game.exePath,
        game.arch,
        includeUnityExplorer
      );
      const updated = { ...game, hasExistingHook: true };
      setGame(updated);
      rememberGame(updated);

      const pid = await launchAndTrackGame(game.exePath);
      setTrackedPid(pid);

      if (nativeEngines.includes(game.engine)) {
        // WOLF RPG 需要在加载 Data/*.wolf 与 System DB 前尽早注入以修复中文路径 + Shift-JIS 混合编码报错
        const injectDelay = game.engine === "wolf_rpg" ? 150 : 700;
        pushToast("info", `已启动游戏 (PID: ${pid})，正在注入原生 Hook 并核验模块...`);
        setTimeout(async () => {
          try {
            const detail = await injectDll(pid, mountedPath);
            pushToast("success", `注入核验通过 (PID: ${pid})：${detail}`);
          } catch (injErr) {
            if (game.engine === "wolf_rpg") {
              setTimeout(async () => {
                try {
                  const detail = await injectDll(pid, mountedPath);
                  pushToast("success", `注入核验通过 (PID: ${pid})：${detail}`);
                } catch (retryErr) {
                  pushToast("error", `自动注入失败：${retryErr}`);
                }
              }, 450);
            } else {
              pushToast("error", `自动注入失败：${injErr}`);
            }
          }
        }, injectDelay);
      } else {
        pushToast("success", `已启动游戏 (PID: ${pid}) 并自动锁定目标进程`);
      }
    } catch (e) {
      pushToast("error", String(e));
    }
  };

  const runMod = async (
    method: string,
    params: Record<string, unknown>,
    label: string
  ) => {
    try {
      await sendModifierCommand(method, params);
      if (method !== "mod.getSnapshot") {
        pushToast("success", `已下发指令：${label}`);
      } else {
        pushToast("info", "已请求游戏同步最新实时快照");
      }
    } catch (e) {
      pushToast("warn", String(e));
    }
  };

  const handleBackupSaves = async (saveDir: string) => {
    try {
      const dst = await backupSaves(saveDir);
      pushToast("success", `存档已备份至：${dst}`);
    } catch (e) {
      pushToast("error", String(e));
    }
  };

  const handleOpenFolder = async (path: string) => {
    try {
      await openFolder(path);
    } catch (e) {
      pushToast("error", String(e));
    }
  };

  const handleOpenAppDataDir = async () => {
    try {
      const dir = await getAppDataPath();
      await openFolder(dir);
    } catch (e) {
      pushToast("error", String(e));
    }
  };

  const handleInjectDll = async (pid: number, dllPath: string) => {
    try {
      const detail = await injectDll(pid, dllPath);
      pushToast("success", `注入核验通过 [${pid}]：${detail}`);
    } catch (e) {
      pushToast("error", String(e));
    }
  };

  const handleScanTexts = async (gameDir: string) => {
    const gid = game?.gameId || "default";
    setScanning(true);
    try {
      const summary = await scanStaticTexts(
        gameDir,
        game?.exePath,
        game?.engine,
        gid
      );
      setScanSummary(summary);
      if (summary.total === 0) {
        pushToast("info", "未扫描到可翻译文本");
      } else {
        const srcLabel =
          summary.source === "runtime_packed" ? "运行中封包透明提取" : "静态解包扫描";
        pushToast(
          "success",
          `${srcLabel}完成：共 ${summary.total} 条（已缓存 ${summary.cachedCount}，待翻译 ${summary.missingCount}）`
        );
      }
    } catch (e) {
      if (String(e).includes("CANCELLED")) {
        pushToast("warn", "已手动停止全量文本扫描");
      } else {
        pushToast("error", String(e));
      }
    } finally {
      setScanning(false);
    }
  };

  const handleStartPretranslate = async () => {
    if (!scanSummary || scanSummary.texts.length === 0) return;
    const gid = game?.gameId || "default";
    try {
      await updateConfig(config);
      setPretranslateStartedAt(Date.now());
      setPretranslateProgress({ done: 0, total: scanSummary.missingCount, failed: 0 });
      const res = await pretranslateStaticTexts(gid, scanSummary.texts);
      setPretranslateProgress(null);
      setPretranslateStartedAt(null);
      await loadCachedEntriesForGame(gid, config.targetLang);
      // 刷新扫描统计，便于断点续翻
      setScanSummary((prev) =>
        prev
          ? {
              ...prev,
              cachedCount: Math.min(prev.total, prev.cachedCount + res.done),
              missingCount: Math.max(0, prev.missingCount - res.done),
            }
          : null
      );
      if (res.cancelled) {
        pushToast("warn", `已暂停预翻译：本次已完成 ${res.done} 条并写入缓存，下次点击可断点续翻`);
      } else if (res.failed > 0) {
        pushToast(
          "warn",
          `预翻译完成：成功 ${res.done} 条，失败 ${res.failed} 条（可再次点击仅补翻失败项）`
        );
      } else {
        pushToast("success", `全量预翻译完成：本次新增写入 ${res.done} 条缓存`);
      }
    } catch (e) {
      setPretranslateProgress(null);
      setPretranslateStartedAt(null);
      pushToast("error", String(e));
    }
  };

  const handleCancelPretranslate = async () => {
    try {
      await cancelPretranslate();
      pushToast("info", "正在暂停当前预翻译任务，已完成批次会自动保留...");
    } catch (e) {
      pushToast("error", String(e));
    }
  };

  const handleCancelAgentTask = async () => {
    try {
      await cancelAgentTask();
      pushToast("info", "已发送停止信号，正在安全中止当前任务...");
    } catch (e) {
      pushToast("error", String(e));
    }
  };

  const handleAgentExtractGlossary = async () => {
    const gid = game?.gameId || "default";
    setExtractingGlossary(true);
    try {
      await updateConfig(config);
      const res = await agentExtractGlossary(gid, scanSummary?.texts ?? []);
      const addedCount = Object.keys(res.glossary).length;
      if (addedCount > 0) {
        const refreshed = await getConfig();
        setConfig(refreshed);
        pushToast(
          "success",
          `勘探 Agent 已提取并合并 ${addedCount} 条游戏专属术语${res.notes ? `（${res.notes}）` : ""}`
        );
      } else {
        pushToast("info", res.notes || "未发现新的待统一专有名词");
      }
    } catch (e) {
      if (String(e).includes("CANCELLED")) {
        pushToast("warn", "已手动停止 AI 术语勘探");
      } else {
        pushToast("error", String(e));
      }
    } finally {
      setExtractingGlossary(false);
    }
  };

  const handleAgentAuditCache = async () => {
    const gid = game?.gameId || "default";
    try {
      const summary = await agentAuditCache(gid);
      setAuditSummary(summary);
      if (summary.totalIssues === 0) {
        pushToast("success", `质检完成（共 ${summary.totalChecked} 条）：全部合格！`);
      } else {
        pushToast("warn", `质检检出 ${summary.totalIssues} 条异常词条，可一键定向修复`);
      }
    } catch (e) {
      pushToast("error", String(e));
    }
  };

  const handleAgentFixAudited = async () => {
    if (!auditSummary || auditSummary.issues.length === 0) return;
    const gid = game?.gameId || "default";
    setFixingAudit(true);
    try {
      await updateConfig(config);
      const batchIssues = auditSummary.issues.slice(0, 80);
      const { fixed, cancelled } = await agentFixAudited(gid, batchIssues);
      await loadCachedEntriesForGame(gid, config.targetLang);
      const nextSummary = await agentAuditCache(gid);
      setAuditSummary(nextSummary);
      if (cancelled) {
        pushToast("warn", `已手动停止审校修复（本次已保存 ${fixed} 条修复结果）`);
      } else {
        pushToast("success", `审校 Agent 已定向修复 ${fixed} 条词条并同步至缓存`);
      }
    } catch (e) {
      if (String(e).includes("CANCELLED")) {
        pushToast("warn", "已手动停止审校修复");
      } else {
        pushToast("error", String(e));
      }
    } finally {
      setFixingAudit(false);
    }
  };

  const handleAgentPolishCache = async () => {
    const gid = game?.gameId || "default";
    setPolishing(true);
    setPolishProgress(null);
    try {
      await updateConfig(config);
      const res = await agentPolishCache(gid, 500);
      await loadCachedEntriesForGame(gid, config.targetLang);
      if (res.cancelled) {
        pushToast(
          "warn",
          `已手动停止 AI 润色：已精修保存 ${res.polished} 条（模型: ${res.modelUsed}）`
        );
      } else if (res.total === 0) {
        pushToast("info", "当前游戏尚无已缓存译文可供润色");
      } else {
        pushToast(
          "success",
          `二阶段 AI 润色完成：共扫描 ${res.total} 条，优化 ${res.polished} 条（模型: ${res.modelUsed}）`
        );
      }
    } catch (e) {
      if (String(e).includes("CANCELLED")) {
        pushToast("warn", "已手动停止 AI 润色");
      } else {
        pushToast("error", String(e));
      }
    } finally {
      setPolishing(false);
      setPolishProgress(null);
    }
  };

  const activeProfile =
    config.llmProfiles.find((p) => p.id === config.activeLlmId) ??
    config.llmProfiles[0];

  const handleRetranslateEntry = async (source: string) => {
    try {
      const fresh = await testTranslation(source);
      await handleEditTranslation(source, fresh);
      pushToast("success", "已完成单句重新润色并写入缓存");
    } catch (err) {
      pushToast("error", `重译失败：${String(err)}`);
    }
  };

  const handleSetLiveMode = async (next: LiveTranslateMode) => {
    try {
      const applied = await setLiveTranslateMode(next);
      setLiveMode(applied);
      if (applied === "running") {
        pushToast("success", "实时翻译已启动（自动翻译新画面并命中缓存）");
      } else if (applied === "paused") {
        pushToast("info", "实时翻译已暂停（仅复用已有缓存，暂停发送新请求）");
      } else {
        pushToast("warn", "实时翻译已停止（保持原文输出并中止进行中的任务）");
      }
    } catch (err) {
      pushToast("error", String(err));
    }
  };

  const debugErrorCount = debugLogs.filter((l) => l.level === "ERROR").length;

  const TAB_TITLES: Record<NavTab, string> = {
    launcher: "游戏接入台",
    translator: "翻译控制台",
    modifier: "修改器面板",
    settings: "模型与引擎设置",
    debug: "诊断日志",
  };

  return (
    <div className="flex h-screen w-screen flex-col bg-[var(--tc-bg)] text-[var(--tc-text-primary)]">
      {/* Cloudflare 风格顶部全局导航栏 */}
      <header className="flex h-12 shrink-0 items-center justify-between border-b border-[var(--tc-border)] bg-[var(--tc-surface-1)] px-4">
        <div className="flex items-center gap-2.5">
          <BrandLogo className="h-6 w-6" />
          <span className="text-[13px] font-semibold tracking-tight text-[var(--tc-text-primary)]">
            Trans Console
          </span>
          <span className="text-[var(--tc-border-strong)]">/</span>
          <span className="text-[13px] text-[var(--tc-text-secondary)]">
            {TAB_TITLES[tab]}
          </span>
          {game && (
            <>
              <span className="hidden text-[var(--tc-border-strong)] md:inline">/</span>
              <span className="hidden max-w-[180px] truncate text-[12px] font-medium text-[var(--tc-text-primary)] md:inline">
                {game.gameName}
              </span>
              <span className="hidden rounded border border-[var(--tc-border)] bg-[var(--tc-surface-3)] px-1.5 py-0.5 font-mono text-[10px] text-[var(--tc-text-secondary)] md:inline">
                {ENGINE_LABELS[game.engine]}
              </span>
            </>
          )}
        </div>

        <div className="flex items-center gap-3 font-mono text-[11px] text-[var(--tc-text-secondary)]">
          {debugEnabled && (
            <>
              <button
                type="button"
                onClick={() => setTab("debug")}
                title="诊断记录正在运行，点击进入诊断面板"
                className="flex items-center gap-1 rounded border border-[var(--tc-brand)] bg-[var(--tc-brand-soft)] px-1.5 py-0.5 text-[10px] font-semibold text-[var(--tc-brand)]"
              >
                <span className="h-1.5 w-1.5 rounded-full bg-[var(--tc-brand)]" />
                DEBUG
              </button>
              <span className="h-3.5 w-px bg-[var(--tc-border)]" />
            </>
          )}
          <div className="flex items-center gap-1 rounded-[5px] border border-[var(--tc-border)] bg-[var(--tc-surface-2)] p-0.5 font-sans">
            <span
              className={`ml-1.5 mr-1 flex items-center gap-1 text-[10px] font-medium ${
                liveMode === "running"
                  ? "text-[var(--tc-success)]"
                  : liveMode === "paused"
                  ? "text-[var(--tc-warn)]"
                  : "text-[var(--tc-text-muted)]"
              }`}
              title="实时翻译开关：可随时手动启动、暂停或停止"
            >
              <span
                className={`h-1.5 w-1.5 rounded-full ${
                  liveMode === "running"
                    ? "bg-[var(--tc-success)]"
                    : liveMode === "paused"
                    ? "bg-[var(--tc-warn)]"
                    : "bg-[var(--tc-text-muted)]"
                }`}
              />
              {liveMode === "running" ? "翻译中" : liveMode === "paused" ? "已暂停" : "已停止"}
            </span>
            <button
              type="button"
              onClick={() => handleSetLiveMode("running")}
              title="启动 / 恢复实时翻译"
              className={`rounded px-1.5 py-0.5 transition-colors ${
                liveMode === "running"
                  ? "bg-[var(--tc-success)] text-white"
                  : "text-[var(--tc-text-secondary)] hover:bg-[var(--tc-surface-hover)] hover:text-[var(--tc-text-primary)]"
              }`}
            >
              <Play className="h-3 w-3" />
            </button>
            <button
              type="button"
              onClick={() => handleSetLiveMode("paused")}
              title="暂停新增翻译（已缓存内容继续显示）"
              className={`rounded px-1.5 py-0.5 transition-colors ${
                liveMode === "paused"
                  ? "bg-[var(--tc-warn)] text-white"
                  : "text-[var(--tc-text-secondary)] hover:bg-[var(--tc-surface-hover)] hover:text-[var(--tc-text-primary)]"
              }`}
            >
              <Pause className="h-3 w-3" />
            </button>
            <button
              type="button"
              onClick={() => handleSetLiveMode("stopped")}
              title="停止实时翻译并中止批量任务"
              className={`rounded px-1.5 py-0.5 transition-colors ${
                liveMode === "stopped"
                  ? "bg-[var(--tc-danger)] text-white"
                  : "text-[var(--tc-text-secondary)] hover:bg-[var(--tc-surface-hover)] hover:text-[var(--tc-text-primary)]"
              }`}
            >
              <Square className="h-3 w-3" />
            </button>
          </div>

          <span className="h-3.5 w-px bg-[var(--tc-border)]" />

          <div className="flex items-center gap-1.5">
            <span
              className={`h-1.5 w-1.5 rounded-full ${
                wsStatus.listening ? "bg-[var(--tc-success)]" : "bg-[var(--tc-danger)]"
              }`}
            />
            <span>WS :{wsStatus.port || "---"}</span>
          </div>

          <span className="h-3.5 w-px bg-[var(--tc-border)]" />

          <div className="flex items-center gap-1.5">
            <span
              className={`h-1.5 w-1.5 rounded-full ${
                wsStatus.connectedClient ? "bg-[var(--tc-brand)]" : "bg-[var(--tc-text-muted)]"
              }`}
            />
            <span className="max-w-[180px] truncate">
              {wsStatus.connectedClient
                ? `${wsStatus.connectedClient} (${wsStatus.connectedEngine})`
                : "未接入游戏"}
            </span>
          </div>

          <span className="h-3.5 w-px bg-[var(--tc-border)]" />

          <button
            type="button"
            onClick={() => setTheme((prev) => (prev === "dark" ? "light" : "dark"))}
            title={theme === "dark" ? "切换日间模式" : "切换夜间模式"}
            className="tc-btn-secondary flex h-7 items-center gap-1.5 px-2 text-[11px]"
          >
            {theme === "dark" ? (
              <>
                <Sun className="h-3.5 w-3.5 text-[#F38020]" />
                <span>日间</span>
              </>
            ) : (
              <>
                <Moon className="h-3.5 w-3.5 text-[#0051C3]" />
                <span>夜间</span>
              </>
            )}
          </button>
        </div>
      </header>

      {/* 主体区域 */}
      <div className="flex min-h-0 flex-1">
        <aside className="flex w-52 shrink-0 flex-col justify-between border-r border-[var(--tc-border)] bg-[var(--tc-surface-1)] py-3">
          <div className="space-y-4">
            <div>
              <div className="mb-1 px-4 text-[10px] font-semibold uppercase tracking-wider text-[var(--tc-text-muted)]">
                工作台
              </div>
              <nav>
                <NavItem
                  active={tab === "launcher"}
                  icon={<FolderOpen className="h-4 w-4" />}
                  label="游戏接入台"
                  onClick={() => setTab("launcher")}
                />
                <NavItem
                  active={tab === "translator"}
                  icon={<Terminal className="h-4 w-4" />}
                  label="翻译控制台"
                  badge={
                    liveEntries.length > 0
                      ? `+${liveEntries.length}`
                      : totalCachedCount > 0
                      ? String(totalCachedCount)
                      : undefined
                  }
                  onClick={() => setTab("translator")}
                />
                <NavItem
                  active={tab === "modifier"}
                  icon={<Gamepad2 className="h-4 w-4" />}
                  label="修改器面板"
                  dot={Boolean(wsStatus.connectedClient)}
                  onClick={() => setTab("modifier")}
                />
              </nav>
            </div>

            <div>
              <div className="mb-1 px-4 text-[10px] font-semibold uppercase tracking-wider text-[var(--tc-text-muted)]">
                配置
              </div>
              <nav>
                <NavItem
                  active={tab === "settings"}
                  icon={<Settings2 className="h-4 w-4" />}
                  label="模型与引擎设置"
                  onClick={() => setTab("settings")}
                />
                <NavItem
                  active={tab === "debug"}
                  icon={<Bug className="h-4 w-4" />}
                  label="诊断日志"
                  badge={
                    debugErrorCount > 0
                      ? String(debugErrorCount)
                      : debugEnabled
                      ? "ON"
                      : undefined
                  }
                  onClick={() => setTab("debug")}
                />
              </nav>
            </div>
          </div>

          <div className="space-y-2.5 border-t border-[var(--tc-border)] px-3 pt-3">
            {game ? (
              <div className="space-y-2">
                <div className="flex items-center justify-between text-[10px] font-medium uppercase tracking-wider text-[var(--tc-text-muted)]">
                  <span>活动目标</span>
                  {trackedPid && (
                    <span className="font-mono text-[var(--tc-success)]">PID {trackedPid}</span>
                  )}
                </div>
                <div className="truncate text-xs font-semibold text-[var(--tc-text-primary)]">
                  {game.gameName}
                </div>
                <div className="flex gap-1.5">
                  <button
                    type="button"
                    onClick={handleLaunchAndAttach}
                    className="tc-btn-primary flex flex-1 items-center justify-center gap-1 py-1 text-[11px]"
                  >
                    <Play className="h-3 w-3" />
                    启动接入
                  </button>
                  {game.saveDir && (
                    <button
                      type="button"
                      onClick={() => handleBackupSaves(game.saveDir!)}
                      title="快速备份存档"
                      className="tc-btn-secondary flex items-center justify-center px-2 py-1 text-[11px]"
                    >
                      <Archive className="h-3 w-3" />
                    </button>
                  )}
                </div>
              </div>
            ) : (
              <div className="text-[11px] leading-relaxed text-[var(--tc-text-muted)]">
                未选定游戏目标
              </div>
            )}

            <div className="border-t border-[var(--tc-border)] pt-2.5 text-[11px]">
              <div className="flex items-center gap-1.5 text-[10px] text-[var(--tc-text-muted)]">
                <Cpu className="h-3 w-3" />
                <span>当前翻译通道</span>
              </div>
              <div className="mt-0.5 truncate font-mono text-[11px] font-medium text-[var(--tc-text-primary)]">
                {config.activeProvider === "openai_compatible"
                  ? activeProfile?.model || "OpenAI 兼容"
                  : config.activeProvider === "bing_free"
                  ? "Bing Free"
                  : "Google Free"}
              </div>
              <div className="font-mono text-[10px] text-[var(--tc-text-muted)]">
                {config.sourceLang} → {config.targetLang}
              </div>
            </div>
          </div>
        </aside>

        <main className="min-w-0 flex-1 overflow-y-auto px-6 py-5">
          {tab === "launcher" && (
            <LauncherView
              exeInput={exeInput}
              setExeInput={setExeInput}
              game={game}
              recentGames={recentGames}
              displayOpts={displayOpts}
              onUpdateDisplayOpts={handleUpdateDisplayOpts}
              onBrowse={handleBrowse}
              onManualDetect={handleManualDetect}
              onSelectRecent={(rg) => {
                setGame(rg);
                setExeInput(rg.exePath);
              }}
              onRemoveRecent={(gid) => {
                setRecentGames((prev) => {
                  const next = prev.filter((g) => g.gameId !== gid);
                  localStorage.setItem(RECENT_GAMES_KEY, JSON.stringify(next));
                  return next;
                });
              }}
              onOverrideEngine={(engine: EngineKind) => {
                if (game) setGame({ ...game, engine });
              }}
              onRequestMount={() => setConfirmMountOpen(true)}
              onLaunchAndAttach={handleLaunchAndAttach}
              includeUnityExplorer={includeUnityExplorer}
              setIncludeUnityExplorer={setIncludeUnityExplorer}
              trackedPid={trackedPid}
              onRestore={handleRestore}
              onBackupSaves={handleBackupSaves}
              onOpenFolder={handleOpenFolder}
              onOpenAppDataDir={handleOpenAppDataDir}
              onDeployFont={async () => {
                if (!game) return;
                const fp = await pickFontFile();
                if (!fp) return;
                try {
                  const dst = await deployGameFont(game.gameDir, game.engine, fp);
                  await handleUpdateDisplayOpts({
                    ...displayOpts,
                    customFont: "TCNextCustomFont",
                  });
                  pushToast("success", `字体已注入至：${dst}`);
                } catch (err) {
                  pushToast("error", String(err));
                }
              }}
              onLaunchWithLocale={async (lePath) => {
                if (!game) return;
                try {
                  const msg = await launchWithLocale(game.exePath, lePath);
                  pushToast("success", msg);
                } catch (err) {
                  pushToast("error", String(err));
                }
              }}
              onListProcesses={listProcesses}
              onInjectDll={handleInjectDll}
            />
          )}

          {tab === "translator" && (
            <TranslatorView
              config={config}
              entries={entries}
              liveEntries={liveEntries}
              totalCachedCount={totalCachedCount}
              liveMode={liveMode}
              onSetLiveMode={handleSetLiveMode}
              gameId={game?.gameId || "default"}
              gameDir={game?.gameDir || null}
              scanning={scanning}
              scanSummary={scanSummary}
              pretranslateProgress={pretranslateProgress}
              pretranslateStartedAt={pretranslateStartedAt}
              lastError={lastTranslationError}
              onDismissError={() => setLastTranslationError(null)}
              onClearLiveStream={() => setLiveEntries([])}
              onExport={handleExportDict}
              onImport={handleImportDict}
              onClearCache={handleClearCache}
              onEditTranslation={handleEditTranslation}
              onUpdateGlossary={(glossary) =>
                handleSaveConfig({ ...config, glossary })
              }
              onScanTexts={handleScanTexts}
              onStartPretranslate={handleStartPretranslate}
              onCancelPretranslate={handleCancelPretranslate}
              onRetranslateEntry={handleRetranslateEntry}
              onExportOfflinePatch={
                game
                  ? async () => {
                      try {
                        const [count, outPath] = await exportOfflinePatch(
                          game.gameDir,
                          game.gameId,
                          game.engine
                        );
                        pushToast(
                          "success",
                          `已生成离线补丁 (${count} 条)：${outPath}`
                        );
                      } catch (err) {
                        pushToast("error", String(err));
                      }
                    }
                  : undefined
              }
              onOpenAppDataDir={handleOpenAppDataDir}
              extractingGlossary={extractingGlossary}
              onAgentExtractGlossary={handleAgentExtractGlossary}
              polishing={polishing}
              polishProgress={polishProgress}
              onAgentPolishCache={handleAgentPolishCache}
              onCancelAgentTask={handleCancelAgentTask}
              auditSummary={auditSummary}
              fixingAudit={fixingAudit}
              onAgentAuditCache={handleAgentAuditCache}
              onAgentFixAudited={handleAgentFixAudited}
              onDismissAudit={() => setAuditSummary(null)}
            />
          )}

          {tab === "modifier" && (
            <ModifierView
              connected={Boolean(wsStatus.connectedClient)}
              trackedPid={trackedPid}
              snapshot={snapshot}
              onRunMod={runMod}
              onToast={pushToast}
            />
          )}

          {tab === "settings" && (
            <SettingsView
              config={config}
              setConfig={setConfig}
              onSaveConfig={handleSaveConfig}
              onTestTranslation={handleTestTranslate}
            />
          )}

          {tab === "debug" && (
            <DebugView
              debugEnabled={debugEnabled}
              onToggleDebug={async (next) => {
                try {
                  const res = await setDebugEnabled(next, game?.gameDir ?? null);
                  setDebugEnabledState(res);
                  pushToast(
                    res ? "info" : "success",
                    res
                      ? "诊断模式已开启：开始记录全链路日志与落盘"
                      : "诊断模式已关闭：已停止日志记录与磁盘写入"
                  );
                } catch (err) {
                  pushToast("error", String(err));
                }
              }}
              logs={debugLogs}
              wsStatus={wsStatus}
              game={game}
              trackedPid={trackedPid}
              onRefreshLogs={() => {
                getDebugLogs().then(setDebugLogs).catch(() => {});
              }}
              onClearLogs={async () => {
                await clearDebugLogs();
                setDebugLogs([]);
                pushToast("info", "已清空调试日志");
              }}
              onGenerateReport={() =>
                getDiagnosticReport(
                  game?.gameDir ?? null,
                  game ? ENGINE_LABELS[game.engine] : null,
                  trackedPid
                )
              }
              onOpenAppDataDir={handleOpenAppDataDir}
              onToast={pushToast}
            />
          )}
        </main>
      </div>

      {/* 挂载前二次确认弹窗（去模糊防掉帧，锐利描边） */}
      {confirmMountOpen && game && (
        <div className="fixed inset-0 z-50 flex items-center justify-center bg-black/45 p-4">
          <div className="tc-card w-full max-w-md p-5">
            <div className="flex items-center gap-2 text-sm font-semibold text-[var(--tc-text-primary)]">
              <AlertTriangle className="h-4 w-4 text-[var(--tc-warn)]" />
              确认挂载桥接插件
            </div>
            {game.engine === "unity_mono" || game.engine === "unity_il2cpp" ? (
              <div className="mt-3 space-y-3 text-xs leading-relaxed text-[var(--tc-text-secondary)]">
                <p>
                  将在 <code className="font-semibold text-[var(--tc-text-primary)]">{game.gameDir}</code> 部署{" "}
                  <code className="font-semibold text-[var(--tc-text-primary)]">BepInEx + XUnity.AutoTranslator</code>，接入本程序本地 AI 接口并写入游戏目录{" "}
                  <code className="font-semibold text-[var(--tc-text-primary)]">Translation/</code>。
                </p>
                <label className="tc-card-inset flex cursor-pointer items-center justify-between px-3 py-2 text-xs text-[var(--tc-text-primary)]">
                  <span>同时注入 UnityExplorer 作弊器（F7 呼出）</span>
                  <input
                    type="checkbox"
                    checked={includeUnityExplorer}
                    onChange={(e) => setIncludeUnityExplorer(e.target.checked)}
                    className="accent-[var(--tc-accent)]"
                  />
                </label>
              </div>
            ) : (
              <p className="mt-3 text-xs leading-relaxed text-[var(--tc-text-secondary)]">
                将在 <code className="font-semibold text-[var(--tc-text-primary)]">{game.gameDir}</code> 备份原始{" "}
                <code className="font-semibold text-[var(--tc-text-primary)]">plugins.js</code>（生成{" "}
                <code className="font-semibold text-[var(--tc-text-primary)]">.tc_bak</code>）并写入{" "}
                <code className="font-semibold text-[var(--tc-text-primary)]">TCNextBridge.js</code>。随时可点击“卸载还原”恢复原状。
              </p>
            )}
            <div className="mt-5 flex justify-end gap-2 border-t border-[var(--tc-border)] pt-3.5">
              <button
                onClick={() => setConfirmMountOpen(false)}
                className="tc-btn-secondary px-3.5 py-1.5 text-xs"
              >
                取消
              </button>
              <button
                onClick={handleMountConfirmed}
                className="tc-btn-primary px-3.5 py-1.5 text-xs"
              >
                确认挂载
              </button>
            </div>
          </div>
        </div>
      )}

      {/* 右下角 Toast（锐利边框 + 左侧语义色条，无 backdrop-blur） */}
      <div className="fixed right-4 bottom-4 z-50 space-y-2">
        {toasts.map((t) => (
          <div
            key={t.id}
            className={`flex max-w-md items-center gap-2.5 rounded-[5px] border border-[var(--tc-border-strong)] border-l-[3px] bg-[var(--tc-surface-1)] px-3.5 py-2.5 text-xs text-[var(--tc-text-primary)] shadow-md ${
              t.kind === "error"
                ? "border-l-[var(--tc-danger)]"
                : t.kind === "warn"
                ? "border-l-[var(--tc-warn)]"
                : t.kind === "success"
                ? "border-l-[var(--tc-success)]"
                : "border-l-[var(--tc-accent)]"
            }`}
          >
            <CheckCircle2
              className={`h-3.5 w-3.5 shrink-0 ${
                t.kind === "error"
                  ? "text-[var(--tc-danger)]"
                  : t.kind === "warn"
                  ? "text-[var(--tc-warn)]"
                  : t.kind === "success"
                  ? "text-[var(--tc-success)]"
                  : "text-[var(--tc-accent-fg)]"
              }`}
            />
            <span className="leading-snug">{t.text}</span>
          </div>
        ))}
      </div>
    </div>
  );
}

function NavItem({
  active,
  icon,
  label,
  badge,
  dot,
  onClick,
}: {
  active: boolean;
  icon: React.ReactNode;
  label: string;
  badge?: string;
  dot?: boolean;
  onClick: () => void;
}) {
  return (
    <button
      onClick={onClick}
      className={`flex w-full items-center justify-between border-l-[3px] px-3.5 py-2 text-[12.5px] font-medium transition-colors duration-100 ${
        active
          ? "border-l-[var(--tc-brand)] bg-[var(--tc-surface-3)] text-[var(--tc-text-primary)]"
          : "border-l-transparent text-[var(--tc-text-secondary)] hover:bg-[var(--tc-surface-hover)] hover:text-[var(--tc-text-primary)]"
      }`}
    >
      <span className="flex items-center gap-2.5">
        <span className={active ? "text-[var(--tc-brand)]" : ""}>{icon}</span>
        <span>{label}</span>
      </span>
      {badge && (
        <span className="rounded border border-[var(--tc-border)] bg-[var(--tc-surface-1)] px-1.5 py-0.2 font-mono text-[10px] text-[var(--tc-text-secondary)]">
          {badge}
        </span>
      )}
      {dot && (
        <span className="h-1.5 w-1.5 rounded-full bg-[var(--tc-success)]" />
      )}
    </button>
  );
}
