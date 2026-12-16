import React, { useMemo, useState } from "react";
import {
  Check,
  Copy,
  Download,
  FolderOpen,
  RefreshCw,
  Search,
  Trash2,
} from "lucide-react";
import { DebugLogEntry } from "../bridge";
import { DetectedGame, ENGINE_LABELS, WsStatusPayload } from "../types";

interface DebugViewProps {
  debugEnabled: boolean;
  onToggleDebug: (enabled: boolean) => void;
  logs: DebugLogEntry[];
  wsStatus: WsStatusPayload;
  game: DetectedGame | null;
  trackedPid: number | null;
  onRefreshLogs: () => void;
  onClearLogs: () => void;
  onGenerateReport: () => Promise<string>;
  onOpenAppDataDir: () => void;
  onToast: (kind: "info" | "success" | "warn" | "error", text: string) => void;
}

const CATEGORIES = ["ALL", "ERROR", "DEBUG", "BOOT", "DETECT", "MOUNT", "LAUNCH", "INJECT", "WS", "HTTP_XUAT", "TRANSLATE", "RESTORE"];

export const DebugView: React.FC<DebugViewProps> = ({
  debugEnabled,
  onToggleDebug,
  logs,
  wsStatus,
  game,
  trackedPid,
  onRefreshLogs,
  onClearLogs,
  onGenerateReport,
  onOpenAppDataDir,
  onToast,
}) => {
  const [catFilter, setCatFilter] = useState("ALL");
  const [query, setQuery] = useState("");
  const [copied, setCopied] = useState(false);
  const [reportPreview, setReportPreview] = useState<string>("");

  const errorCount = useMemo(
    () => logs.filter((l) => l.level === "ERROR").length,
    [logs]
  );

  const filtered = useMemo(() => {
    const q = query.trim().toLowerCase();
    return [...logs]
      .reverse()
      .filter((l) => {
        if (catFilter === "ERROR" && l.level !== "ERROR") return false;
        if (catFilter !== "ALL" && catFilter !== "ERROR" && l.category !== catFilter) {
          return false;
        }
        if (!q) return true;
        return (
          l.message.toLowerCase().includes(q) ||
          l.category.toLowerCase().includes(q) ||
          l.level.toLowerCase().includes(q)
        );
      });
  }, [logs, catFilter, query]);

  const handleCopyReport = async () => {
    try {
      const report = await onGenerateReport();
      setReportPreview(report);
      await navigator.clipboard.writeText(report);
      setCopied(true);
      onToast("success", "已复制完整脱敏诊断报告到剪贴板，直接粘贴发给我即可定位问题");
      setTimeout(() => setCopied(false), 2000);
    } catch (err) {
      onToast("error", `生成诊断报告失败: ${String(err)}`);
    }
  };

  const handleDownloadReport = async () => {
    try {
      const report = await onGenerateReport();
      setReportPreview(report);
      const blob = new Blob([report], { type: "text/plain;charset=utf-8" });
      const url = URL.createObjectURL(blob);
      const a = document.createElement("a");
      a.href = url;
      a.download = `tc-next-diagnostic-${Date.now()}.txt`;
      a.click();
      URL.revokeObjectURL(url);
      onToast("success", "已导出诊断报告文件 (.txt)");
    } catch (err) {
      onToast("error", `导出诊断报告失败: ${String(err)}`);
    }
  };

  return (
    <div className="flex h-full flex-col gap-4">
      {/* 页头 */}
      <div className="flex flex-wrap items-end justify-between gap-3 border-b border-[var(--tc-border)] pb-3.5">
        <div>
          <h1 className="text-lg font-semibold tracking-tight text-[var(--tc-text-primary)]">
            诊断与调试日志
          </h1>
          <p className="mt-0.5 text-xs text-[var(--tc-text-secondary)]">
            实时记录挂载、启动、DLL 注入、WS/HTTP 握手与翻译异常（已自动脱敏隐藏 API Key），日志同步写入 <code className="font-mono">tc_data/tc_debug.log</code>
          </p>
        </div>

        <div className="flex flex-wrap items-center gap-2">
          <button
            type="button"
            onClick={() => onToggleDebug(!debugEnabled)}
            className={`inline-flex items-center gap-2 rounded-[5px] border px-3 py-1.5 text-xs font-medium transition-colors duration-100 ${
              debugEnabled
                ? "border-[var(--tc-brand)] bg-[var(--tc-brand-soft)] text-[var(--tc-brand)]"
                : "border-[var(--tc-border-strong)] bg-[var(--tc-surface-1)] text-[var(--tc-text-secondary)] hover:text-[var(--tc-text-primary)]"
            }`}
          >
            <span
              className={`h-2 w-2 rounded-full ${
                debugEnabled ? "bg-[var(--tc-brand)]" : "bg-[var(--tc-text-muted)]"
              }`}
            />
            {debugEnabled ? "诊断记录：已开启" : "诊断记录：已关闭"}
          </button>
          <button
            type="button"
            onClick={handleCopyReport}
            className="tc-btn-primary inline-flex items-center gap-1.5 px-3.5 py-1.5 text-xs"
          >
            {copied ? <Check className="h-3.5 w-3.5" /> : <Copy className="h-3.5 w-3.5" />}
            {copied ? "已复制诊断报告" : "一键复制诊断报告"}
          </button>
          <button
            type="button"
            onClick={handleDownloadReport}
            className="tc-btn-secondary inline-flex items-center gap-1.5 px-3 py-1.5 text-xs"
          >
            <Download className="h-3.5 w-3.5" />
            导出 .txt
          </button>
          <button
            type="button"
            onClick={onOpenAppDataDir}
            className="tc-btn-secondary inline-flex items-center gap-1.5 px-3 py-1.5 text-xs"
          >
            <FolderOpen className="h-3.5 w-3.5" />
            打开日志目录
          </button>
        </div>
      </div>

      {/* 关键运行状态一览 */}
      <div className="grid grid-cols-2 gap-3 lg:grid-cols-4">
        <div className="tc-card px-3.5 py-2.5">
          <div className="text-[10px] font-medium uppercase tracking-wider text-[var(--tc-text-muted)]">
            WS 监听状态
          </div>
          <div className="mt-1 font-mono text-xs font-semibold text-[var(--tc-text-primary)]">
            {wsStatus.listening ? `127.0.0.1:${wsStatus.port}` : "未监听"}
          </div>
        </div>
        <div className="tc-card px-3.5 py-2.5">
          <div className="text-[10px] font-medium uppercase tracking-wider text-[var(--tc-text-muted)]">
            已接入游戏客户端
          </div>
          <div className="mt-1 truncate font-mono text-xs font-semibold text-[var(--tc-text-primary)]">
            {wsStatus.connectedClient
              ? `${wsStatus.connectedClient} (${wsStatus.connectedEngine})`
              : "未接入"}
          </div>
        </div>
        <div className="tc-card px-3.5 py-2.5">
          <div className="text-[10px] font-medium uppercase tracking-wider text-[var(--tc-text-muted)]">
            选定目标 / PID
          </div>
          <div className="mt-1 truncate font-mono text-xs font-semibold text-[var(--tc-text-primary)]">
            {game ? `${ENGINE_LABELS[game.engine]} · ${trackedPid ? `PID ${trackedPid}` : "未启动"}` : "无"}
          </div>
        </div>
        <div className="tc-card px-3.5 py-2.5">
          <div className="text-[10px] font-medium uppercase tracking-wider text-[var(--tc-text-muted)]">
            日志总计 / 报错
          </div>
          <div className="mt-1 font-mono text-xs font-semibold">
            <span className="text-[var(--tc-text-primary)]">{logs.length}</span>
            <span className="mx-1.5 text-[var(--tc-text-muted)]">/</span>
            <span className={errorCount > 0 ? "text-[var(--tc-danger)]" : "text-[var(--tc-success)]"}>
              {errorCount} ERROR
            </span>
          </div>
        </div>
      </div>

      {/* 日志控制台 */}
      <section className="tc-card flex min-h-0 flex-1 flex-col overflow-hidden">
        <div className="flex flex-wrap items-center justify-between gap-2 border-b border-[var(--tc-border)] bg-[var(--tc-surface-3)]/50 px-3.5 py-2.5">
          <div className="flex flex-wrap gap-1">
            {CATEGORIES.map((cat) => (
              <button
                key={cat}
                type="button"
                onClick={() => setCatFilter(cat)}
                className={`rounded-[4px] border px-2 py-0.5 font-mono text-[10px] font-medium transition-colors duration-100 ${
                  catFilter === cat
                    ? "border-[var(--tc-brand)] bg-[var(--tc-brand-soft)] text-[var(--tc-brand)]"
                    : "border-[var(--tc-border)] bg-[var(--tc-surface-1)] text-[var(--tc-text-secondary)] hover:text-[var(--tc-text-primary)]"
                }`}
              >
                {cat === "ALL" ? "全部" : cat}
              </button>
            ))}
          </div>

          <div className="flex items-center gap-2">
            <div className="relative w-44">
              <Search className="pointer-events-none absolute top-1/2 left-2.5 h-3.5 w-3.5 -translate-y-1/2 text-[var(--tc-text-muted)]" />
              <input
                value={query}
                onChange={(e) => setQuery(e.target.value)}
                placeholder="筛选日志关键字..."
                className="tc-input w-full py-1 pr-2 pl-8 text-xs"
              />
            </div>
            <button
              type="button"
              onClick={onRefreshLogs}
              title="刷新日志"
              className="tc-btn-secondary p-1.5"
            >
              <RefreshCw className="h-3.5 w-3.5" />
            </button>
            <button
              type="button"
              onClick={onClearLogs}
              title="清空日志"
              className="tc-btn-danger p-1.5"
            >
              <Trash2 className="h-3.5 w-3.5" />
            </button>
          </div>
        </div>

        <div className="flex-1 overflow-y-auto divide-y divide-[var(--tc-border)] font-mono text-[11px]">
          {filtered.length === 0 ? (
            <div className="flex h-full min-h-[180px] flex-col items-center justify-center gap-2 px-6 text-center text-xs text-[var(--tc-text-muted)]">
              {!debugEnabled && logs.length === 0 ? (
                <>
                  <span>诊断记录默认关闭（日常游戏零性能与磁盘写入开销）。</span>
                  <span>
                    需要排查故障时，点击右上角 <strong className="text-[var(--tc-text-primary)]">「诊断记录」</strong> 开启，复现一次问题后点击「一键复制诊断报告」即可。
                  </span>
                </>
              ) : (
                <span>暂无匹配日志</span>
              )}
            </div>
          ) : (
            filtered.map((entry) => (
              <div
                key={entry.id}
                className="flex items-start gap-2.5 px-3.5 py-1.5 hover:bg-[var(--tc-surface-hover)]"
              >
                <span className="shrink-0 text-[var(--tc-text-muted)]">{entry.timestamp}</span>
                <span
                  className={`w-11 shrink-0 font-semibold ${
                    entry.level === "ERROR"
                      ? "text-[var(--tc-danger)]"
                      : entry.level === "WARN"
                      ? "text-[var(--tc-warn)]"
                      : "text-[var(--tc-success)]"
                  }`}
                >
                  {entry.level}
                </span>
                <span className="w-20 shrink-0 truncate text-[var(--tc-accent-fg)]">
                  [{entry.category}]
                </span>
                <span className="min-w-0 flex-1 break-all text-[var(--tc-text-primary)]">
                  {entry.message}
                </span>
              </div>
            ))
          )}
        </div>
      </section>

      {reportPreview && (
        <section className="tc-card overflow-hidden">
          <div className="flex items-center justify-between border-b border-[var(--tc-border)] bg-[var(--tc-surface-3)]/50 px-3.5 py-2 text-xs">
            <span className="font-semibold text-[var(--tc-text-primary)]">
              最近一次生成的诊断报告预览（含 BepInEx / NativeHook 文件日志）
            </span>
            <button
              type="button"
              onClick={() => setReportPreview("")}
              className="text-[11px] text-[var(--tc-text-muted)] hover:text-[var(--tc-text-primary)]"
            >
              收起
            </button>
          </div>
          <pre className="max-h-44 overflow-y-auto p-3 font-mono text-[10.5px] leading-relaxed whitespace-pre-wrap text-[var(--tc-text-secondary)]">
            {reportPreview}
          </pre>
        </section>
      )}
    </div>
  );
};
