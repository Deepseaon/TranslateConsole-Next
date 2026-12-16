import React, { useEffect, useState } from "react";
import {
  AlertTriangle,
  Archive,
  FileCode2,
  FolderOpen,
  Play,
  RefreshCw,
  RotateCcw,
  Trash2,
  Upload,
} from "lucide-react";
import {
  DetectedGame,
  DisplayOptions,
  ENGINE_LABELS,
  EngineKind,
  ProcessInfo,
} from "../types";

interface LauncherViewProps {
  exeInput: string;
  setExeInput: (v: string) => void;
  game: DetectedGame | null;
  trackedPid?: number | null;
  recentGames: DetectedGame[];
  displayOpts: DisplayOptions;
  onUpdateDisplayOpts: (next: DisplayOptions) => void;
  onBrowse: () => void;
  onManualDetect: () => void;
  onSelectRecent: (g: DetectedGame) => void;
  onRemoveRecent: (gameId: string) => void;
  onOverrideEngine: (engine: EngineKind) => void;
  onRequestMount: () => void;
  onLaunchAndAttach: () => void;
  includeUnityExplorer: boolean;
  setIncludeUnityExplorer: (v: boolean) => void;
  onRestore: () => void;
  onBackupSaves: (saveDir: string) => void;
  onOpenFolder: (path: string) => void;
  onOpenAppDataDir: () => void;
  onDeployFont: () => void;
  onLaunchWithLocale: (leProcPath: string) => void;
  onListProcesses: () => Promise<ProcessInfo[]>;
  onInjectDll: (pid: number, dllPath: string) => void;
}

export const LauncherView: React.FC<LauncherViewProps> = ({
  exeInput,
  setExeInput,
  game,
  trackedPid,
  recentGames,
  displayOpts,
  onUpdateDisplayOpts,
  onBrowse,
  onManualDetect,
  onSelectRecent,
  onRemoveRecent,
  onOverrideEngine,
  onRequestMount,
  onLaunchAndAttach,
  includeUnityExplorer,
  setIncludeUnityExplorer,
  onRestore,
  onBackupSaves,
  onOpenFolder,
  onOpenAppDataDir,
  onDeployFont,
  onLaunchWithLocale,
  onListProcesses,
  onInjectDll,
}) => {
  const [configTab, setConfigTab] = useState<"display" | "advanced">("display");
  const [lePath, setLePath] = useState(
    () => localStorage.getItem("tc_next_le_path") || "C:\\Tools\\LE\\LEProc.exe"
  );
  const [procs, setProcs] = useState<ProcessInfo[]>([]);
  const [procFilter, setProcFilter] = useState("");
  const [selectedPid, setSelectedPid] = useState<number>(0);
  const [dllPath, setDllPath] = useState("");
  const [loadingProcs, setLoadingProcs] = useState(false);

  const refreshProcs = async () => {
    setLoadingProcs(true);
    try {
      const list = await onListProcesses();
      setProcs(list);
      if (list.length > 0 && !selectedPid) {
        setSelectedPid(list[0].pid);
      }
    } finally {
      setLoadingProcs(false);
    }
  };

  useEffect(() => {
    if (configTab === "advanced" && procs.length === 0) {
      refreshProcs().catch(() => {});
    }
  }, [configTab]);

  const filteredProcs = procs.filter(
    (p) =>
      !procFilter.trim() ||
      p.name.toLowerCase().includes(procFilter.toLowerCase()) ||
      p.title.toLowerCase().includes(procFilter.toLowerCase()) ||
      String(p.pid).includes(procFilter.trim())
  );

  return (
    <div className="space-y-5">
      {/* Cloudflare 风格页面标题头 */}
      <div className="flex flex-wrap items-end justify-between gap-3 border-b border-[var(--tc-border)] pb-4">
        <div>
          <h1 className="text-lg font-semibold tracking-tight text-[var(--tc-text-primary)]">
            游戏接入台
          </h1>
          <p className="mt-0.5 text-xs text-[var(--tc-text-secondary)]">
            直接将游戏 <code className="font-mono">.exe</code> 或根目录拖入窗口，自动识别 RPG Maker、Unity、Ren'Py、Kirikiri 并部署桥接
          </p>
        </div>
        <button
          type="button"
          onClick={onOpenAppDataDir}
          className="tc-btn-secondary inline-flex items-center gap-1.5 px-3 py-1.5 text-xs"
        >
          <FolderOpen className="h-3.5 w-3.5" />
          打开数据目录
        </button>
      </div>

      {/* 目标程序选择条 */}
      <section className="tc-card p-4">
        <div className="flex flex-col gap-2.5 sm:flex-row sm:items-center">
          <div className="flex items-center gap-2 text-xs font-medium text-[var(--tc-text-secondary)] sm:w-28 shrink-0">
            <Upload className="h-3.5 w-3.5 text-[var(--tc-brand)]" />
            <span>目标程序路径</span>
          </div>
          <input
            value={exeInput}
            onChange={(e) => setExeInput(e.target.value)}
            placeholder="拖入或粘贴游戏 .exe / 根目录路径..."
            className="tc-input flex-1 px-3 py-1.5 font-mono text-xs"
          />
          <div className="flex gap-2 shrink-0">
            <button
              type="button"
              onClick={onBrowse}
              className="tc-btn-secondary px-3 py-1.5 text-xs"
            >
              浏览文件
            </button>
            <button
              type="button"
              onClick={onManualDetect}
              className="tc-btn-primary px-3.5 py-1.5 text-xs"
            >
              识别引擎
            </button>
          </div>
        </div>
      </section>

      {/* 当前游戏详情与主操作面板 */}
      {game && (
        <section className="tc-card overflow-hidden">
          <div className="flex flex-col justify-between gap-4 border-b border-[var(--tc-border)] bg-[var(--tc-surface-3)]/50 px-5 py-3.5 lg:flex-row lg:items-center">
            <div className="flex flex-wrap items-center gap-2.5">
              <span className="text-sm font-semibold text-[var(--tc-text-primary)]">
                {game.gameName}
              </span>
              <span className="rounded border border-[var(--tc-border)] bg-[var(--tc-surface-1)] px-2 py-0.5 font-mono text-[11px] font-medium text-[var(--tc-text-primary)]">
                {ENGINE_LABELS[game.engine]}
              </span>
              <span className="font-mono text-[11px] text-[var(--tc-text-muted)]">
                {game.arch}
              </span>
              {game.hasExistingHook && (
                <span className="inline-flex items-center gap-1 text-[11px] font-medium text-[var(--tc-success)]">
                  <span className="h-1.5 w-1.5 rounded-full bg-[var(--tc-success)]" />
                  已挂载
                </span>
              )}
              {game.isPacked && (
                <span className="inline-flex items-center gap-1 text-[11px] font-medium text-[var(--tc-warn)]">
                  <span className="h-1.5 w-1.5 rounded-full bg-[var(--tc-warn)]" />
                  封包模式
                </span>
              )}
              {trackedPid && (
                <span className="font-mono text-[11px] text-[var(--tc-success)]">
                  PID {trackedPid}
                </span>
              )}
            </div>

            <div className="flex flex-wrap items-center gap-2">
              <button
                type="button"
                onClick={onLaunchAndAttach}
                className="tc-btn-primary inline-flex items-center gap-1.5 px-3.5 py-1.5 text-xs"
              >
                <Play className="h-3.5 w-3.5" />
                一键启动并接入
              </button>
              <button
                type="button"
                onClick={onRequestMount}
                className="tc-btn-secondary inline-flex items-center gap-1.5 px-3 py-1.5 text-xs"
              >
                <FileCode2 className="h-3.5 w-3.5" />
                仅挂载
              </button>
              {game.saveDir && (
                <button
                  type="button"
                  onClick={() => onBackupSaves(game.saveDir!)}
                  className="tc-btn-secondary inline-flex items-center gap-1.5 px-3 py-1.5 text-xs"
                >
                  <Archive className="h-3.5 w-3.5" />
                  备份存档
                </button>
              )}
              <button
                type="button"
                onClick={onRestore}
                className="tc-btn-danger inline-flex items-center gap-1.5 px-3 py-1.5 text-xs"
              >
                <RotateCcw className="h-3.5 w-3.5" />
                卸载还原
              </button>
            </div>
          </div>

          <div className="grid grid-cols-1 divide-y divide-[var(--tc-border)] text-xs md:grid-cols-2 md:divide-x md:divide-y-0">
            <div className="flex items-center justify-between gap-2 px-5 py-2.5">
              <span className="text-[var(--tc-text-muted)] shrink-0">游戏目录</span>
              <button
                type="button"
                onClick={() => onOpenFolder(game.gameDir)}
                className="truncate font-mono text-[11px] text-[var(--tc-accent-fg)] hover:underline"
              >
                {game.gameDir}
              </button>
            </div>
            <div className="flex items-center justify-between gap-2 px-5 py-2.5">
              <span className="text-[var(--tc-text-muted)] shrink-0">存档目录</span>
              {game.saveDir ? (
                <button
                  type="button"
                  onClick={() => onOpenFolder(game.saveDir!)}
                  className="truncate font-mono text-[11px] text-[var(--tc-accent-fg)] hover:underline"
                >
                  {game.saveDir}
                </button>
              ) : (
                <span className="text-[11px] text-[var(--tc-text-muted)]">未检测到独立存档目录</span>
              )}
            </div>
          </div>

          {(game.engine === "unity_mono" || game.engine === "unity_il2cpp") && (
            <div className="flex flex-wrap items-center justify-between gap-2 border-t border-[var(--tc-border)] bg-[var(--tc-surface-3)]/40 px-5 py-2.5 text-xs">
              <span className="text-[var(--tc-text-secondary)]">
                Unity 部署策略：<code className="font-mono text-[var(--tc-text-primary)]">BepInEx + XUnity.AutoTranslator</code>（自动接入本地翻译端点）
              </span>
              <label className="inline-flex cursor-pointer items-center gap-2 font-medium text-[var(--tc-text-primary)]">
                <input
                  type="checkbox"
                  checked={includeUnityExplorer}
                  onChange={(e) => setIncludeUnityExplorer(e.target.checked)}
                  className="accent-[var(--tc-accent)]"
                />
                同时注入 UnityExplorer 作弊器（F7）
              </label>
            </div>
          )}

          {(game.conflicts.length > 0 || game.warnings.length > 0) && (
            <div className="space-y-1 border-t border-[var(--tc-border)] bg-[var(--tc-warn-soft)] px-5 py-2.5 text-xs text-[var(--tc-warn)]">
              {[...game.conflicts, ...game.warnings].map((msg, idx) => (
                <div key={idx} className="flex items-center gap-2">
                  <AlertTriangle className="h-3.5 w-3.5 shrink-0" />
                  <span>{msg}</span>
                </div>
              ))}
            </div>
          )}
        </section>
      )}

      {/* 下半区双栏：左侧最近游戏数据表，右侧运行配置 */}
      <div className="grid grid-cols-1 gap-5 xl:grid-cols-12">
        {/* 最近游戏表 */}
        <section className="tc-card flex flex-col overflow-hidden xl:col-span-7">
          <div className="flex items-center justify-between border-b border-[var(--tc-border)] px-4 py-3">
            <h2 className="text-xs font-semibold text-[var(--tc-text-primary)]">
              最近游戏记录
            </h2>
            <span className="font-mono text-[11px] text-[var(--tc-text-muted)]">
              共 {recentGames.length} 项
            </span>
          </div>

          {recentGames.length === 0 ? (
            <div className="flex flex-1 items-center justify-center py-14 text-xs text-[var(--tc-text-muted)]">
              暂无历史记录，选择或拖入游戏程序后将自动归档至此
            </div>
          ) : (
            <div className="overflow-x-auto">
              <table className="w-full text-left text-xs">
                <thead className="border-b border-[var(--tc-border)] bg-[var(--tc-surface-3)] text-[11px] font-medium text-[var(--tc-text-secondary)]">
                  <tr>
                    <th className="px-4 py-2">游戏名称</th>
                    <th className="px-3 py-2">引擎</th>
                    <th className="px-3 py-2">目录路径</th>
                    <th className="w-12 px-3 py-2 text-right">操作</th>
                  </tr>
                </thead>
                <tbody className="divide-y divide-[var(--tc-border)]">
                  {recentGames.map((rg) => {
                    const active = game?.gameId === rg.gameId;
                    return (
                      <tr
                        key={rg.gameId}
                        onClick={() => onSelectRecent(rg)}
                        className={`cursor-pointer transition-colors duration-100 ${
                          active
                            ? "bg-[var(--tc-accent-soft)]"
                            : "hover:bg-[var(--tc-surface-hover)]"
                        }`}
                      >
                        <td className="px-4 py-2.5 font-medium text-[var(--tc-text-primary)]">
                          <div className="flex items-center gap-2">
                            {active && (
                              <span className="h-1.5 w-1.5 shrink-0 rounded-full bg-[var(--tc-brand)]" />
                            )}
                            <span className="max-w-[160px] truncate">{rg.gameName}</span>
                          </div>
                        </td>
                        <td className="px-3 py-2.5 font-mono text-[11px] text-[var(--tc-text-secondary)] whitespace-nowrap">
                          {ENGINE_LABELS[rg.engine]}
                        </td>
                        <td className="max-w-[220px] truncate px-3 py-2.5 font-mono text-[11px] text-[var(--tc-text-muted)]">
                          {rg.gameDir}
                        </td>
                        <td className="px-3 py-2.5 text-right">
                          <button
                            type="button"
                            onClick={(e) => {
                              e.stopPropagation();
                              onRemoveRecent(rg.gameId);
                            }}
                            title="移除记录"
                            className="rounded p-1 text-[var(--tc-text-muted)] hover:bg-[var(--tc-danger-soft)] hover:text-[var(--tc-danger)]"
                          >
                            <Trash2 className="h-3.5 w-3.5" />
                          </button>
                        </td>
                      </tr>
                    );
                  })}
                </tbody>
              </table>
            </div>
          )}
        </section>

        {/* 运行参数与高级注入 */}
        <section className="tc-card flex flex-col overflow-hidden xl:col-span-5">
          <div className="flex items-center gap-5 border-b border-[var(--tc-border)] px-4">
            <button
              type="button"
              onClick={() => setConfigTab("display")}
              className={`border-b-2 py-3 text-xs font-medium transition-colors duration-100 ${
                configTab === "display"
                  ? "border-[var(--tc-brand)] text-[var(--tc-text-primary)]"
                  : "border-transparent text-[var(--tc-text-secondary)] hover:text-[var(--tc-text-primary)]"
              }`}
            >
              渲染与字体
            </button>
            <button
              type="button"
              onClick={() => setConfigTab("advanced")}
              className={`border-b-2 py-3 text-xs font-medium transition-colors duration-100 ${
                configTab === "advanced"
                  ? "border-[var(--tc-brand)] text-[var(--tc-text-primary)]"
                  : "border-transparent text-[var(--tc-text-secondary)] hover:text-[var(--tc-text-primary)]"
              }`}
            >
              转区与原生注入
            </button>
          </div>

          <div className="p-4">
            {configTab === "display" ? (
              <div className="space-y-4">
                <div>
                  <div className="mb-1.5 flex items-center justify-between text-xs">
                    <span className="text-[var(--tc-text-secondary)]">字号缩放比例</span>
                    <span className="font-mono font-medium text-[var(--tc-text-primary)]">
                      {displayOpts.fontScale}%
                    </span>
                  </div>
                  <input
                    type="range"
                    min={70}
                    max={140}
                    step={5}
                    value={displayOpts.fontScale}
                    onChange={(e) =>
                      onUpdateDisplayOpts({
                        ...displayOpts,
                        fontScale: Number(e.target.value),
                      })
                    }
                    className="w-full accent-[var(--tc-accent)]"
                  />
                  <div className="tc-card-inset mt-2 px-3 py-2">
                    <div className="text-[10px] text-[var(--tc-text-muted)]">预览效果</div>
                    <div
                      className="mt-0.5 text-[var(--tc-text-primary)]"
                      style={{ fontSize: `${Math.round((13 * displayOpts.fontScale) / 100)}px` }}
                    >
                      勇者获得了 100 金币！
                    </div>
                  </div>
                </div>

                <div className="space-y-1.5">
                  <label className="block text-xs text-[var(--tc-text-secondary)]">
                    自定义字体名称
                  </label>
                  <div className="flex gap-2">
                    <input
                      value={displayOpts.customFont}
                      onChange={(e) =>
                        onUpdateDisplayOpts({
                          ...displayOpts,
                          customFont: e.target.value,
                        })
                      }
                      placeholder="Microsoft YaHei 或留空"
                      className="tc-input flex-1 px-2.5 py-1.5 text-xs"
                    />
                    <button
                      type="button"
                      disabled={!game}
                      onClick={onDeployFont}
                      className="tc-btn-secondary px-3 py-1.5 text-xs whitespace-nowrap"
                    >
                      部署 .ttf
                    </button>
                  </div>
                </div>

                <div className="divide-y divide-[var(--tc-border)] rounded-[5px] border border-[var(--tc-border)]">
                  <label className="flex cursor-pointer items-center justify-between px-3 py-2 text-xs">
                    <span>长句自动换行防溢出（WordWrap）</span>
                    <input
                      type="checkbox"
                      checked={displayOpts.wordWrap}
                      onChange={(e) =>
                        onUpdateDisplayOpts({
                          ...displayOpts,
                          wordWrap: e.target.checked,
                        })
                      }
                      className="accent-[var(--tc-accent)]"
                    />
                  </label>
                  <label className="flex cursor-pointer items-center justify-between px-3 py-2 text-xs">
                    <span>拦截非致命字体/脚本报错</span>
                    <input
                      type="checkbox"
                      checked={displayOpts.hideErrors}
                      onChange={(e) =>
                        onUpdateDisplayOpts({
                          ...displayOpts,
                          hideErrors: e.target.checked,
                        })
                      }
                      className="accent-[var(--tc-accent)]"
                    />
                  </label>
                </div>
              </div>
            ) : (
              <div className="space-y-4">
                {game && (
                  <div className="space-y-1.5">
                    <label className="block text-xs text-[var(--tc-text-secondary)]">
                      手动覆写引擎类型
                    </label>
                    <select
                      value={game.engine}
                      onChange={(e) => onOverrideEngine(e.target.value as EngineKind)}
                      className="tc-input w-full px-2.5 py-1.5 text-xs"
                    >
                      {Object.entries(ENGINE_LABELS).map(([k, v]) => (
                        <option key={k} value={k}>
                          {v}
                        </option>
                      ))}
                    </select>
                  </div>
                )}

                <div className="space-y-1.5">
                  <label className="block text-xs text-[var(--tc-text-secondary)]">
                    LocaleEmulator 日区转区路径
                  </label>
                  <div className="flex gap-2">
                    <input
                      value={lePath}
                      onChange={(e) => {
                        setLePath(e.target.value);
                        localStorage.setItem("tc_next_le_path", e.target.value);
                      }}
                      className="tc-input flex-1 px-2.5 py-1.5 font-mono text-xs"
                    />
                    <button
                      type="button"
                      disabled={!game}
                      onClick={() => onLaunchWithLocale(lePath)}
                      className="tc-btn-secondary px-3 py-1.5 text-xs whitespace-nowrap"
                    >
                      LE 启动
                    </button>
                  </div>
                </div>

                <div className="space-y-2 border-t border-[var(--tc-border)] pt-3">
                  <div className="flex items-center justify-between">
                    <span className="text-xs font-medium text-[var(--tc-text-secondary)]">
                      原生进程 DLL 注入
                    </span>
                    <button
                      type="button"
                      onClick={refreshProcs}
                      className="tc-btn-secondary inline-flex items-center gap-1 px-2 py-1 text-[11px]"
                    >
                      <RefreshCw className={`h-3 w-3 ${loadingProcs ? "animate-spin" : ""}`} />
                      刷新
                    </button>
                  </div>
                  <input
                    value={procFilter}
                    onChange={(e) => setProcFilter(e.target.value)}
                    placeholder="过滤进程名或 PID..."
                    className="tc-input w-full px-2.5 py-1.5 text-xs"
                  />
                  <select
                    value={selectedPid}
                    onChange={(e) => setSelectedPid(Number(e.target.value))}
                    className="tc-input w-full px-2.5 py-1.5 font-mono text-xs"
                  >
                    <option value={0}>选择目标进程...</option>
                    {filteredProcs.slice(0, 80).map((p) => (
                      <option key={p.pid} value={p.pid}>
                        [{p.pid}] {p.name} {p.title ? `- ${p.title}` : ""}
                      </option>
                    ))}
                  </select>
                  <div className="flex gap-2">
                    <input
                      value={dllPath}
                      onChange={(e) => setDllPath(e.target.value)}
                      placeholder="DLL 路径..."
                      className="tc-input flex-1 px-2.5 py-1.5 font-mono text-xs"
                    />
                    <button
                      type="button"
                      disabled={!selectedPid || !dllPath.trim()}
                      onClick={() => onInjectDll(selectedPid, dllPath)}
                      className="tc-btn-primary px-3 py-1.5 text-xs whitespace-nowrap"
                    >
                      注入
                    </button>
                  </div>
                </div>
              </div>
            )}
          </div>
        </section>
      </div>
    </div>
  );
};
