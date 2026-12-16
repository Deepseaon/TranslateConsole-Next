import React, { useDeferredValue, useEffect, useMemo, useState } from "react";
import {
  BookOpen,
  Check,
  ChevronLeft,
  ChevronRight,
  Compass,
  Download,
  FolderOpen,
  Layers,
  Pause,
  PenLine,
  Play,
  Plus,
  RefreshCw,
  Search,
  ShieldCheck,
  Square,
  Trash2,
  Upload,
  X,
} from "lucide-react";
import {
  AuditSummary,
  LiveTranslateMode,
  PolishProgress,
  PretranslateProgress,
  ScanSummary,
} from "../bridge";
import { TranslationEntry, TranslatorConfig } from "../types";

interface TranslatorViewProps {
  config: TranslatorConfig;
  entries: TranslationEntry[];
  liveEntries: TranslationEntry[];
  totalCachedCount?: number;
  liveMode: LiveTranslateMode;
  onSetLiveMode: (mode: LiveTranslateMode) => void;
  gameId: string;
  gameDir: string | null;
  scanning?: boolean;
  scanSummary?: ScanSummary | null;
  pretranslateProgress: PretranslateProgress | null;
  pretranslateStartedAt?: number | null;
  lastError?: string | null;
  onDismissError?: () => void;
  onClearLiveStream?: () => void;
  onExport: () => void;
  onImport: (ev: React.ChangeEvent<HTMLInputElement>) => void;
  onClearCache: () => void;
  onEditTranslation: (source: string, newTranslated: string) => void;
  onUpdateGlossary: (glossary: Record<string, string>) => void;
  onScanTexts: (gameDir: string) => void;
  onStartPretranslate: () => void;
  onCancelPretranslate: () => void;
  onRetranslateEntry?: (source: string) => Promise<void>;
  onExportOfflinePatch?: () => void;
  onOpenAppDataDir?: () => void;
  extractingGlossary?: boolean;
  onAgentExtractGlossary?: () => void;
  polishing?: boolean;
  polishProgress?: PolishProgress | null;
  onAgentPolishCache?: () => void;
  onCancelAgentTask?: () => void;
  auditSummary?: AuditSummary | null;
  fixingAudit?: boolean;
  onAgentAuditCache?: () => void;
  onAgentFixAudited?: () => void;
  onDismissAudit?: () => void;
}

const PAGE_SIZE = 60;

const BUILTIN_RPG_GLOSSARY: Record<string, string> = {
  "ステータス": "状态",
  "スキル": "技能",
  "アイテム": "道具",
  "装備": "装备",
  "セーブ": "存档",
  "ロード": "读档",
  "タイトル": "标题",
  "ニューゲーム": "新游戏",
  "コンティニュー": "继续游戏",
  "オプション": "设置",
  "経験値": "经验值",
  "攻撃力": "攻击力",
  "防御力": "防御力",
  "魔法力": "魔法力",
  "敏捷性": "敏捷",
  "運": "幸运",
  "ギルド": "冒险者公会",
  "勇者": "勇者",
  "魔王": "魔王",
  "宿屋": "旅馆",
  "道具屋": "道具店",
  "武器屋": "武器店",
  "防具屋": "防具店",
  "回復薬": "恢复药",
  "ポーション": "药水",
  "状態異常": "异常状态",
  "毒": "中毒",
  "麻痺": "麻痹",
  "暗闇": "致盲",
  "沈黙": "沉默",
  "戦闘不能": "无法战斗",
};

export const TranslatorView: React.FC<TranslatorViewProps> = ({
  config,
  entries,
  liveEntries,
  totalCachedCount,
  liveMode,
  onSetLiveMode,
  gameId,
  gameDir,
  scanning,
  scanSummary,
  pretranslateProgress,
  pretranslateStartedAt,
  lastError,
  onDismissError,
  onClearLiveStream,
  onExport,
  onImport,
  onClearCache,
  onEditTranslation,
  onUpdateGlossary,
  onScanTexts,
  onStartPretranslate,
  onCancelPretranslate,
  onRetranslateEntry,
  onExportOfflinePatch,
  onOpenAppDataDir,
  extractingGlossary,
  onAgentExtractGlossary,
  polishing,
  polishProgress,
  onAgentPolishCache,
  onCancelAgentTask,
  auditSummary,
  fixingAudit,
  onAgentAuditCache,
  onAgentFixAudited,
  onDismissAudit,
}) => {
  const [query, setQuery] = useState("");
  const deferredQuery = useDeferredValue(query);
  const [filterMode, setFilterMode] = useState<"all" | "cached" | "fresh">("fresh");
  const [page, setPage] = useState(0);
  const [selectedSource, setSelectedSource] = useState<string | null>(null);
  const [draftTranslated, setDraftTranslated] = useState("");
  const [retranslating, setRetranslating] = useState(false);

  const [glossaryOpen, setGlossaryOpen] = useState(false);
  const [glossarySearch, setGlossarySearch] = useState("");
  const [newTermSrc, setNewTermSrc] = useState("");
  const [newTermDst, setNewTermDst] = useState("");

  // 当开始批量预翻译时，自动切到「实时新增」视图，方便实时盯看滚动产出
  useEffect(() => {
    if (pretranslateProgress && pretranslateProgress.done === 0) {
      setFilterMode("fresh");
      setPage(0);
    }
  }, [Boolean(pretranslateProgress)]);

  // 合并视图：最新新增置顶 + 历史缓存去重
  const combinedEntries = useMemo(() => {
    if (liveEntries.length === 0) return entries;
    const seen = new Set(liveEntries.map((e) => e.source));
    return [...liveEntries, ...entries.filter((e) => !seen.has(e.source))];
  }, [liveEntries, entries]);

  const stats = useMemo(() => {
    const cached = totalCachedCount ?? entries.filter((e) => e.cached).length;
    const fresh = liveEntries.length;
    return { total: cached, cached, fresh };
  }, [entries, liveEntries.length, totalCachedCount]);

  const speedInfo = useMemo(() => {
    if (!pretranslateProgress || !pretranslateStartedAt || pretranslateProgress.done <= 0) {
      return null;
    }
    const elapsedSec = Math.max(1, (Date.now() - pretranslateStartedAt) / 1000);
    const rate = pretranslateProgress.done / elapsedSec;
    const remain = Math.max(
      0,
      pretranslateProgress.total - pretranslateProgress.done - (pretranslateProgress.failed ?? 0)
    );
    const etaSec = rate > 0.01 ? Math.round(remain / rate) : 0;
    const etaText =
      etaSec >= 60 ? `${Math.floor(etaSec / 60)}分${etaSec % 60}秒` : `${etaSec}秒`;
    return { rate: rate.toFixed(1), etaText };
  }, [pretranslateProgress, pretranslateStartedAt]);

  const filtered = useMemo(() => {
    const q = deferredQuery.trim().toLowerCase();
    const base =
      filterMode === "fresh"
        ? liveEntries
        : filterMode === "cached"
        ? entries
        : combinedEntries;
    if (!q) return base;
    return base.filter(
      (e) =>
        e.source.toLowerCase().includes(q) ||
        e.translated.toLowerCase().includes(q)
    );
  }, [combinedEntries, liveEntries, entries, deferredQuery, filterMode]);

  useEffect(() => {
    setPage(0);
  }, [deferredQuery, filterMode, gameId]);

  const totalPages = Math.max(1, Math.ceil(filtered.length / PAGE_SIZE));
  const safePage = Math.min(page, totalPages - 1);
  const pagedEntries = useMemo(
    () => filtered.slice(safePage * PAGE_SIZE, (safePage + 1) * PAGE_SIZE),
    [filtered, safePage]
  );

  const selectedEntry = useMemo(
    () => combinedEntries.find((e) => e.source === selectedSource) ?? null,
    [combinedEntries, selectedSource]
  );

  useEffect(() => {
    if (selectedEntry) {
      setDraftTranslated(selectedEntry.translated);
    }
  }, [selectedEntry?.source, selectedEntry?.translated]);

  const matchedGlossary = useMemo(() => {
    if (!selectedEntry) return [];
    const pairs = Object.entries(config.glossary || {});
    return pairs.filter(([src]) => src && selectedEntry.source.includes(src));
  }, [selectedEntry, config.glossary]);

  const glossaryPairs = useMemo(() => {
    const q = glossarySearch.trim().toLowerCase();
    return Object.entries(config.glossary || {}).filter(
      ([k, v]) => !q || k.toLowerCase().includes(q) || v.toLowerCase().includes(q)
    );
  }, [config.glossary, glossarySearch]);

  const handleSaveDraft = () => {
    if (!selectedEntry) return;
    onEditTranslation(selectedEntry.source, draftTranslated);
  };

  const handleRetranslate = async () => {
    if (!selectedEntry || !onRetranslateEntry) return;
    setRetranslating(true);
    try {
      await onRetranslateEntry(selectedEntry.source);
    } finally {
      setRetranslating(false);
    }
  };

  return (
    <div className="flex h-full flex-col gap-4">
      {/* Cloudflare 风格页面头部 */}
      <div className="flex flex-wrap items-end justify-between gap-3 border-b border-[var(--tc-border)] pb-3.5">
        <div>
          <h1 className="text-lg font-semibold tracking-tight text-[var(--tc-text-primary)]">
            翻译控制台
          </h1>
          <p className="mt-0.5 text-xs text-[var(--tc-text-secondary)]">
            支持整包扫描预翻译（MV/MZ、VX Ace、封包运行态、Ren'Py）、实时词库精校与离线补丁导出
          </p>
        </div>
        <div className="flex flex-wrap items-center gap-2">
          {scanning ? (
            <button
              type="button"
              onClick={onCancelAgentTask}
              title="立即停止全量文本扫描"
              className="tc-btn-danger inline-flex items-center gap-1.5 px-3 py-1.5 text-xs"
            >
              <Square className="h-3.5 w-3.5" />
              停止扫描
            </button>
          ) : (
            <button
              type="button"
              disabled={!gameDir || Boolean(pretranslateProgress) || Boolean(polishing)}
              onClick={() => gameDir && onScanTexts(gameDir)}
              className="tc-btn-primary inline-flex items-center gap-1.5 px-3 py-1.5 text-xs"
            >
              <Layers className="h-3.5 w-3.5" />
              扫描全量文本
            </button>
          )}

          {scanSummary && !pretranslateProgress && (
            <button
              type="button"
              disabled={scanSummary.missingCount === 0 || Boolean(polishing)}
              onClick={onStartPretranslate}
              className="inline-flex items-center gap-1.5 rounded-[5px] bg-[var(--tc-brand)] px-3 py-1.5 text-xs font-medium text-white transition-opacity hover:opacity-90 disabled:opacity-45"
            >
              <Play className="h-3.5 w-3.5" />
              {scanSummary.missingCount > 0
                ? `并发预翻译 (${scanSummary.missingCount})`
                : "已全部缓存"}
            </button>
          )}

          {pretranslateProgress && (
            <button
              type="button"
              onClick={onCancelPretranslate}
              className="tc-btn-danger inline-flex items-center gap-1.5 px-3 py-1.5 text-xs"
            >
              <Square className="h-3.5 w-3.5" />
              停止预翻译
            </button>
          )}

          {onAgentExtractGlossary &&
            (extractingGlossary ? (
              <button
                type="button"
                onClick={onCancelAgentTask}
                title="立即中止正在运行的 AI 术语勘探任务"
                className="tc-btn-danger inline-flex items-center gap-1.5 px-3 py-1.5 text-xs"
              >
                <Square className="h-3.5 w-3.5" />
                停止勘探
              </button>
            ) : (
              <button
                type="button"
                disabled={
                  Boolean(pretranslateProgress) || Boolean(polishing) || Boolean(fixingAudit)
                }
                onClick={onAgentExtractGlossary}
                title="勘探 Agent：自动抽样分析本游戏高频人名/地名/道具名并统一加入术语表（使用润色/审校专用模型，未指定则跟随主模型）"
                className="tc-btn-secondary inline-flex items-center gap-1.5 px-3 py-1.5 text-xs"
              >
                <Compass className="h-3.5 w-3.5" />
                AI 术语勘探
              </button>
            ))}

          {onAgentPolishCache &&
            (polishing ? (
              <button
                type="button"
                onClick={onCancelAgentTask}
                title="立即停止二阶段 AI 润色（已完成批次会自动保留）"
                className="tc-btn-danger inline-flex items-center gap-1.5 px-3 py-1.5 text-xs"
              >
                <Square className="h-3.5 w-3.5" />
                {polishProgress
                  ? `停止润色 (${polishProgress.done}/${polishProgress.total})`
                  : "停止润色"}
              </button>
            ) : (
              <button
                type="button"
                disabled={
                  Boolean(pretranslateProgress) ||
                  Boolean(extractingGlossary) ||
                  Boolean(fixingAudit)
                }
                onClick={onAgentPolishCache}
                title="二阶段独立 AI 润色：使用设置中指定的独立润色模型，对当前已缓存译文做二次文风精修并写回"
                className="tc-btn-secondary inline-flex items-center gap-1.5 px-3 py-1.5 text-xs"
              >
                <PenLine className="h-3.5 w-3.5" />
                AI 润色
              </button>
            ))}

          {onAgentAuditCache && (
            <button
              type="button"
              disabled={Boolean(fixingAudit) || Boolean(pretranslateProgress) || Boolean(polishing)}
              onClick={onAgentAuditCache}
              title="毫秒级规则质检：筛查残留日文、术语不统一、控制符异常与拒答残留"
              className="tc-btn-secondary inline-flex items-center gap-1.5 px-3 py-1.5 text-xs"
            >
              <ShieldCheck className="h-3.5 w-3.5" />
              译文质检
            </button>
          )}

          {onExportOfflinePatch && (
            <button
              type="button"
              onClick={onExportOfflinePatch}
              className="tc-btn-secondary inline-flex items-center gap-1.5 px-3 py-1.5 text-xs"
            >
              <Download className="h-3.5 w-3.5" />
              生成离线补丁
            </button>
          )}
        </div>
      </div>

      {/* 实时翻译手动起停控制条 */}
      <section className="tc-card flex flex-wrap items-center justify-between gap-3 px-4 py-2.5 text-xs">
        <div className="flex items-center gap-2.5">
          <span
            className={`inline-flex items-center gap-1.5 rounded-[4px] border px-2 py-0.5 text-[11px] font-semibold ${
              liveMode === "running"
                ? "border-[var(--tc-success)]/40 bg-[var(--tc-success-soft)] text-[var(--tc-success)]"
                : liveMode === "paused"
                ? "border-[var(--tc-warn)]/40 bg-[var(--tc-warn-soft)] text-[var(--tc-warn)]"
                : "border-[var(--tc-border-strong)] bg-[var(--tc-surface-3)] text-[var(--tc-text-muted)]"
            }`}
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
            {liveMode === "running"
              ? "实时翻译运行中"
              : liveMode === "paused"
              ? "实时翻译已暂停"
              : "实时翻译已停止"}
          </span>
          <span className="text-[11px] text-[var(--tc-text-secondary)]">
            {liveMode === "running"
              ? "自动拦截游戏画面新文本并实时翻译（已缓存词条 0 延迟命中）"
              : liveMode === "paused"
              ? "已缓存译文继续生效，暂不向模型发送新请求（随时可恢复）"
              : "完全停止实时翻译与批量任务，新画面保持原文输出"}
          </span>
        </div>

        <div className="flex items-center gap-1.5">
          <button
            type="button"
            disabled={liveMode === "running"}
            onClick={() => onSetLiveMode("running")}
            className={`inline-flex items-center gap-1 rounded-[5px] px-2.5 py-1 text-xs font-medium transition-colors ${
              liveMode === "running"
                ? "bg-[var(--tc-success)] text-white opacity-90"
                : "tc-btn-secondary hover:border-[var(--tc-success)] hover:text-[var(--tc-success)]"
            }`}
          >
            <Play className="h-3 w-3" />
            {liveMode === "paused" ? "继续" : "启动"}
          </button>
          <button
            type="button"
            disabled={liveMode === "paused"}
            onClick={() => onSetLiveMode("paused")}
            className={`inline-flex items-center gap-1 rounded-[5px] px-2.5 py-1 text-xs font-medium transition-colors ${
              liveMode === "paused"
                ? "bg-[var(--tc-warn)] text-white opacity-90"
                : "tc-btn-secondary hover:border-[var(--tc-warn)] hover:text-[var(--tc-warn)]"
            }`}
          >
            <Pause className="h-3 w-3" />
            暂停
          </button>
          <button
            type="button"
            disabled={liveMode === "stopped"}
            onClick={() => onSetLiveMode("stopped")}
            className={`inline-flex items-center gap-1 rounded-[5px] px-2.5 py-1 text-xs font-medium transition-colors ${
              liveMode === "stopped"
                ? "bg-[var(--tc-danger)] text-white opacity-90"
                : "tc-btn-secondary hover:border-[var(--tc-danger)] hover:text-[var(--tc-danger)]"
            }`}
          >
            <Square className="h-3 w-3" />
            停止
          </button>
        </div>
      </section>

      {lastError && (
        <div className="flex items-center justify-between gap-3 rounded-[5px] border border-[var(--tc-danger)]/40 border-l-[3px] border-l-[var(--tc-danger)] bg-[var(--tc-danger-soft)] px-3.5 py-2 text-xs text-[var(--tc-danger)]">
          <span className="truncate">翻译异常：{lastError}</span>
          {onDismissError && (
            <button
              type="button"
              onClick={onDismissError}
              className="shrink-0 font-medium underline"
            >
              关闭
            </button>
          )}
        </div>
      )}

      {polishing && (
        <section className="tc-card flex flex-wrap items-center justify-between gap-3 border-l-[3px] border-l-[var(--tc-brand)] px-4 py-2.5 text-xs">
          <div className="flex flex-wrap items-center gap-3">
            <span className="font-semibold text-[var(--tc-text-primary)]">
              二阶段 AI 润色运行中
            </span>
            <span className="font-mono text-[11px] text-[var(--tc-text-secondary)]">
              {polishProgress
                ? `进度 ${polishProgress.done} / ${polishProgress.total} · 已精修更新 ${polishProgress.polished} 条`
                : "正在加载待润色缓存并连接润色模型..."}
            </span>
          </div>
          <button
            type="button"
            onClick={onCancelAgentTask}
            className="tc-btn-danger inline-flex items-center gap-1.5 px-2.5 py-1 text-xs"
          >
            <Square className="h-3 w-3" />
            立即停止
          </button>
        </section>
      )}

      {auditSummary && (
        <section className="tc-card flex flex-wrap items-center justify-between gap-3 border-l-[3px] border-l-[var(--tc-accent)] px-4 py-2.5 text-xs">
          <div className="flex flex-wrap items-center gap-3 font-mono text-[11px]">
            <span className="font-sans font-semibold text-[var(--tc-text-primary)]">
              质检报告（共查 {auditSummary.totalChecked} 条）
            </span>
            {auditSummary.totalIssues === 0 ? (
              <span className="text-[var(--tc-success)]">全部合格，未发现异常词条</span>
            ) : (
              <>
                <span className="text-[var(--tc-warn)]">
                  异常 <b>{auditSummary.totalIssues}</b> 条
                </span>
                {auditSummary.kanaCount > 0 && (
                  <span className="text-[var(--tc-text-secondary)]">
                    残留假名 {auditSummary.kanaCount}
                  </span>
                )}
                {auditSummary.glossaryCount > 0 && (
                  <span className="text-[var(--tc-text-secondary)]">
                    术语不统一 {auditSummary.glossaryCount}
                  </span>
                )}
                {auditSummary.placeholderCount > 0 && (
                  <span className="text-[var(--tc-text-secondary)]">
                    控制符异常 {auditSummary.placeholderCount}
                  </span>
                )}
                {auditSummary.refusalCount > 0 && (
                  <span className="text-[var(--tc-danger)]">
                    拒答残留 {auditSummary.refusalCount}
                  </span>
                )}
              </>
            )}
          </div>
          <div className="flex items-center gap-2">
            {auditSummary.totalIssues > 0 &&
              onAgentFixAudited &&
              (fixingAudit ? (
                <button
                  type="button"
                  onClick={onCancelAgentTask}
                  className="tc-btn-danger inline-flex items-center gap-1.5 px-3 py-1 text-xs"
                >
                  <Square className="h-3 w-3" />
                  停止修复
                </button>
              ) : (
                <button
                  type="button"
                  onClick={onAgentFixAudited}
                  className="tc-btn-primary inline-flex items-center gap-1.5 px-3 py-1 text-xs"
                >
                  <RefreshCw className="h-3 w-3" />
                  {`审校 Agent 定向修复 (${Math.min(auditSummary.totalIssues, 80)})`}
                </button>
              ))}
            {onDismissAudit && (
              <button
                type="button"
                onClick={onDismissAudit}
                className="tc-btn-secondary px-2 py-1 text-[11px]"
              >
                关闭
              </button>
            )}
          </div>
        </section>
      )}

      {/* 扫描统计 / 预翻译进度条 */}
      {(scanSummary || pretranslateProgress) && (
        <section className="tc-card space-y-2 px-4 py-3 text-xs">
          <div className="flex flex-wrap items-center justify-between gap-2 font-mono text-[11px]">
            <div className="flex flex-wrap items-center gap-4">
              {scanSummary && (
                <>
                  <span className="font-sans font-medium text-[var(--tc-text-primary)]">
                    {scanSummary.source === "runtime_packed"
                      ? "封包运行态提取"
                      : "静态解包扫描"}
                  </span>
                  <span className="text-[var(--tc-text-secondary)]">
                    总计 <b className="text-[var(--tc-text-primary)]">{scanSummary.total}</b>
                  </span>
                  <span className="text-[var(--tc-success)]">
                    已缓存 <b>{scanSummary.cachedCount}</b>
                  </span>
                  <span className="text-[var(--tc-accent-fg)]">
                    待翻译 <b>{scanSummary.missingCount}</b>
                  </span>
                </>
              )}
            </div>

            {pretranslateProgress && (
              <div className="flex flex-wrap items-center gap-3">
                <span>
                  已完成 <b>{pretranslateProgress.done}</b> / {pretranslateProgress.total}
                </span>
                {speedInfo && (
                  <span className="text-[var(--tc-success)]">
                    {speedInfo.rate} 条/秒 · 预计剩余 {speedInfo.etaText}
                  </span>
                )}
                {(pretranslateProgress.failed ?? 0) > 0 && (
                  <span className="text-[var(--tc-danger)]">
                    失败 {pretranslateProgress.failed}
                  </span>
                )}
              </div>
            )}
          </div>

          {pretranslateProgress && pretranslateProgress.total > 0 && (
            <>
              <div className="h-1.5 overflow-hidden rounded-full bg-[var(--tc-surface-3)]">
                <div
                  className="h-full bg-[var(--tc-brand)] transition-[width] duration-150"
                  style={{
                    width: `${Math.min(
                      100,
                      Math.round(
                        ((pretranslateProgress.done + (pretranslateProgress.failed ?? 0)) /
                          pretranslateProgress.total) *
                          100
                      )
                    )}%`,
                  }}
                />
              </div>
              {pretranslateProgress.sample && (
                <div className="truncate text-[11px] text-[var(--tc-text-muted)]">
                  最新写入：{pretranslateProgress.sample}
                </div>
              )}
            </>
          )}
        </section>
      )}

      {/* 主从分栏：左侧高性能分页数据表 + 右侧精校面板 */}
      <div className="grid min-h-0 flex-1 grid-cols-1 gap-4 xl:grid-cols-12">
        <section className="tc-card flex min-h-[420px] flex-col overflow-hidden xl:col-span-7">
          {/* 表头工具条 */}
          <div className="flex flex-wrap items-center justify-between gap-2.5 border-b border-[var(--tc-border)] bg-[var(--tc-surface-3)]/50 px-3.5 py-2.5">
            <div className="flex items-center gap-3 font-mono text-[11px]">
              <span className="inline-flex items-center gap-1.5 text-[var(--tc-accent-fg)]">
                <span
                  className={`h-1.5 w-1.5 rounded-full ${
                    pretranslateProgress || stats.fresh > 0
                      ? "animate-pulse bg-[var(--tc-brand)]"
                      : "bg-[var(--tc-text-muted)]"
                  }`}
                />
                实时新增 <b>{stats.fresh}</b>
              </span>
              <span className="text-[var(--tc-success)]">
                总缓存 <b>{stats.total}</b>
              </span>
            </div>

            <div className="flex flex-wrap items-center gap-2">
              <div className="relative w-44">
                <Search className="pointer-events-none absolute top-1/2 left-2.5 h-3.5 w-3.5 -translate-y-1/2 text-[var(--tc-text-muted)]" />
                <input
                  value={query}
                  onChange={(e) => setQuery(e.target.value)}
                  placeholder="检索原文或译文..."
                  className="tc-input w-full py-1 pr-2 pl-8 text-xs"
                />
              </div>

              <div className="flex overflow-hidden rounded-[5px] border border-[var(--tc-border)] text-[11px]">
                {(
                  [
                    ["fresh", "实时新增"],
                    ["all", "全部"],
                    ["cached", "缓存"],
                  ] as const
                ).map(([k, lbl]) => (
                  <button
                    key={k}
                    type="button"
                    onClick={() => setFilterMode(k)}
                    className={`px-2 py-1 transition-colors duration-100 ${
                      filterMode === k
                        ? "bg-[var(--tc-accent)] font-medium text-white"
                        : "bg-[var(--tc-surface-1)] text-[var(--tc-text-secondary)] hover:text-[var(--tc-text-primary)]"
                    }`}
                  >
                    {lbl}
                  </button>
                ))}
              </div>

              {filterMode === "fresh" && liveEntries.length > 0 && onClearLiveStream && (
                <button
                  type="button"
                  onClick={onClearLiveStream}
                  className="tc-btn-secondary px-2 py-1 text-[11px]"
                >
                  清屏
                </button>
              )}

              <button
                type="button"
                onClick={() => setGlossaryOpen(true)}
                className="tc-btn-secondary inline-flex items-center gap-1 px-2 py-1 text-[11px]"
              >
                <BookOpen className="h-3 w-3" />
                术语 ({Object.keys(config.glossary || {}).length})
              </button>

              <label
                title="导入 JSON"
                className="tc-btn-secondary inline-flex cursor-pointer items-center px-2 py-1 text-[11px]"
              >
                <Upload className="h-3 w-3" />
                <input type="file" accept=".json" onChange={onImport} className="hidden" />
              </label>

              <button
                type="button"
                onClick={onExport}
                title="导出 JSON"
                className="tc-btn-secondary inline-flex items-center px-2 py-1 text-[11px]"
              >
                <Download className="h-3 w-3" />
              </button>

              {onOpenAppDataDir && (
                <button
                  type="button"
                  onClick={onOpenAppDataDir}
                  title="打开缓存目录"
                  className="tc-btn-secondary inline-flex items-center px-2 py-1 text-[11px]"
                >
                  <FolderOpen className="h-3 w-3" />
                </button>
              )}

              <button
                type="button"
                onClick={onClearCache}
                title={`清空 ${gameId} 缓存`}
                className="tc-btn-danger inline-flex items-center px-2 py-1 text-[11px]"
              >
                <Trash2 className="h-3 w-3" />
              </button>
            </div>
          </div>

          {/* 高性能分页列表（每页 60 条，零卡顿） */}
          <div className="flex-1 overflow-y-auto divide-y divide-[var(--tc-border)]">
            {pagedEntries.length === 0 ? (
              <div className="flex h-full min-h-[240px] items-center justify-center p-8 text-center text-xs text-[var(--tc-text-muted)]">
                {filterMode === "fresh"
                  ? "当前暂无实时新增翻译。开始「并发预翻译」或在游戏中触发未缓存的新文本时，译文会按最新顺序实时滚屏显示在此。"
                  : "暂无匹配的词条记录。点击“扫描全量文本”或启动游戏接入后，译文将在此实时汇总。"}
              </div>
            ) : (
              pagedEntries.map((item) => {
                const isSelected = selectedSource === item.source;
                return (
                  <div
                    key={`${item.source}-${item.cached ? "c" : "f"}`}
                    onClick={() => setSelectedSource(item.source)}
                    className={`cursor-pointer border-l-[3px] px-3.5 py-2 transition-colors duration-75 ${
                      isSelected
                        ? "border-l-[var(--tc-brand)] bg-[var(--tc-accent-soft)]"
                        : "border-l-transparent hover:bg-[var(--tc-surface-hover)]"
                    }`}
                  >
                    <div className="flex items-start justify-between gap-2">
                      <p className="line-clamp-1 text-[11.5px] text-[var(--tc-text-secondary)]">
                        {item.source}
                      </p>
                      <span
                        className={`shrink-0 font-mono text-[10px] ${
                          item.cached
                            ? "text-[var(--tc-success)]"
                            : "text-[var(--tc-brand)]"
                        }`}
                      >
                        {item.cached ? "CACHE" : `${item.timestamp || "LIVE"} · NEW`}
                      </span>
                    </div>
                    <p className="mt-0.5 line-clamp-1 text-xs font-medium text-[var(--tc-text-primary)]">
                      {item.translated}
                    </p>
                  </div>
                );
              })
            )}
          </div>

          {/* 底部分页栏 */}
          {filtered.length > PAGE_SIZE && (
            <div className="flex items-center justify-between border-t border-[var(--tc-border)] bg-[var(--tc-surface-3)]/40 px-3.5 py-2 font-mono text-[11px] text-[var(--tc-text-secondary)]">
              <span>
                第 {safePage + 1} / {totalPages} 页（共 {filtered.length} 条）
              </span>
              <div className="flex items-center gap-1.5">
                <button
                  type="button"
                  disabled={safePage === 0}
                  onClick={() => setPage((p) => Math.max(0, p - 1))}
                  className="tc-btn-secondary inline-flex items-center px-2 py-0.5 text-[11px]"
                >
                  <ChevronLeft className="h-3.5 w-3.5" />
                </button>
                <button
                  type="button"
                  disabled={safePage >= totalPages - 1}
                  onClick={() => setPage((p) => Math.min(totalPages - 1, p + 1))}
                  className="tc-btn-secondary inline-flex items-center px-2 py-0.5 text-[11px]"
                >
                  <ChevronRight className="h-3.5 w-3.5" />
                </button>
              </div>
            </div>
          )}
        </section>

        {/* 右侧词条精校面板 */}
        <section className="tc-card flex min-h-[420px] flex-col overflow-hidden xl:col-span-5">
          <div className="flex items-center justify-between border-b border-[var(--tc-border)] bg-[var(--tc-surface-3)]/50 px-4 py-2.5">
            <span className="text-xs font-semibold text-[var(--tc-text-primary)]">
              词条详情与精校
            </span>
            {selectedEntry && (
              <span className="font-mono text-[10px] text-[var(--tc-text-muted)]">
                {selectedEntry.provider}
              </span>
            )}
          </div>

          {selectedEntry ? (
            <div className="flex flex-1 flex-col gap-3.5 p-4">
              <div>
                <div className="mb-1 text-[11px] font-medium text-[var(--tc-text-secondary)]">
                  原文
                </div>
                <div className="tc-card-inset max-h-36 overflow-y-auto p-3 font-mono text-xs leading-relaxed whitespace-pre-wrap text-[var(--tc-text-secondary)]">
                  {selectedEntry.source}
                </div>
              </div>

              {matchedGlossary.length > 0 && (
                <div>
                  <div className="mb-1 text-[11px] font-medium text-[var(--tc-text-secondary)]">
                    命中术语约束
                  </div>
                  <div className="flex flex-wrap gap-1.5">
                    {matchedGlossary.map(([src, dst]) => (
                      <span
                        key={src}
                        className="rounded border border-[var(--tc-border)] bg-[var(--tc-surface-3)] px-2 py-0.5 font-mono text-[11px] text-[var(--tc-text-primary)]"
                      >
                        {src} → {dst}
                      </span>
                    ))}
                  </div>
                </div>
              )}

              <div className="flex flex-1 flex-col">
                <div className="mb-1 flex items-center justify-between text-[11px]">
                  <span className="font-medium text-[var(--tc-text-secondary)]">译文编辑</span>
                  <span className="font-mono text-[10px] text-[var(--tc-text-muted)]">
                    {draftTranslated.length} 字符
                  </span>
                </div>
                <textarea
                  value={draftTranslated}
                  onChange={(e) => setDraftTranslated(e.target.value)}
                  rows={6}
                  className="tc-input flex-1 resize-none p-3 text-xs leading-relaxed"
                />
              </div>

              <div className="flex items-center justify-between gap-2 border-t border-[var(--tc-border)] pt-3">
                {onRetranslateEntry && (
                  <button
                    type="button"
                    disabled={retranslating}
                    onClick={handleRetranslate}
                    className="tc-btn-secondary inline-flex items-center gap-1.5 px-3 py-1.5 text-xs"
                  >
                    <RefreshCw
                      className={`h-3.5 w-3.5 ${retranslating ? "animate-spin" : ""}`}
                    />
                    {retranslating ? "重译中..." : "单句重译"}
                  </button>
                )}

                <button
                  type="button"
                  onClick={handleSaveDraft}
                  className="tc-btn-primary ml-auto inline-flex items-center gap-1.5 px-3.5 py-1.5 text-xs"
                >
                  <Check className="h-3.5 w-3.5" />
                  保存覆盖缓存
                </button>
              </div>
            </div>
          ) : (
            <div className="flex flex-1 items-center justify-center p-8 text-center text-xs text-[var(--tc-text-muted)]">
              点击左侧表格中的任意词条以查看全文、术语匹配并进行精修或重译
            </div>
          )}
        </section>
      </div>

      {/* 术语表弹窗（无模糊防掉帧） */}
      {glossaryOpen && (
        <div className="fixed inset-0 z-50 flex items-center justify-center bg-black/45 p-4">
          <div className="tc-card flex max-h-[82vh] w-full max-w-2xl flex-col overflow-hidden">
            <div className="flex items-center justify-between border-b border-[var(--tc-border)] px-5 py-3">
              <span className="text-sm font-semibold text-[var(--tc-text-primary)]">
                术语表管理（Glossary）
              </span>
              <button
                type="button"
                onClick={() => setGlossaryOpen(false)}
                className="rounded p-1 text-[var(--tc-text-muted)] hover:bg-[var(--tc-surface-hover)] hover:text-[var(--tc-text-primary)]"
              >
                <X className="h-4 w-4" />
              </button>
            </div>

            <div className="space-y-2.5 border-b border-[var(--tc-border)] bg-[var(--tc-surface-3)]/40 p-4">
              <div className="flex flex-wrap gap-2">
                <input
                  value={newTermSrc}
                  onChange={(e) => setNewTermSrc(e.target.value)}
                  placeholder="原文"
                  className="tc-input flex-1 px-2.5 py-1.5 text-xs"
                />
                <input
                  value={newTermDst}
                  onChange={(e) => setNewTermDst(e.target.value)}
                  placeholder="目标译文"
                  className="tc-input flex-1 px-2.5 py-1.5 text-xs"
                />
                <button
                  type="button"
                  disabled={!newTermSrc.trim() || !newTermDst.trim()}
                  onClick={() => {
                    onUpdateGlossary({
                      ...(config.glossary || {}),
                      [newTermSrc.trim()]: newTermDst.trim(),
                    });
                    setNewTermSrc("");
                    setNewTermDst("");
                  }}
                  className="tc-btn-primary inline-flex items-center gap-1 px-3 py-1.5 text-xs"
                >
                  <Plus className="h-3.5 w-3.5" />
                  添加
                </button>
                <button
                  type="button"
                  onClick={() =>
                    onUpdateGlossary({
                      ...BUILTIN_RPG_GLOSSARY,
                      ...(config.glossary || {}),
                    })
                  }
                  className="tc-btn-secondary px-3 py-1.5 text-xs"
                >
                  导入 RPG 常用术语
                </button>
              </div>

              <div className="relative">
                <Search className="pointer-events-none absolute top-1/2 left-2.5 h-3.5 w-3.5 -translate-y-1/2 text-[var(--tc-text-muted)]" />
                <input
                  value={glossarySearch}
                  onChange={(e) => setGlossarySearch(e.target.value)}
                  placeholder="筛选术语..."
                  className="tc-input w-full py-1.5 pr-3 pl-8 text-xs"
                />
              </div>
            </div>

            <div className="flex-1 overflow-y-auto divide-y divide-[var(--tc-border)]">
              {glossaryPairs.length === 0 ? (
                <div className="py-10 text-center text-xs text-[var(--tc-text-muted)]">
                  暂无术语条目
                </div>
              ) : (
                glossaryPairs.map(([src, dst]) => (
                  <div
                    key={src}
                    className="flex items-center justify-between px-4 py-2 text-xs hover:bg-[var(--tc-surface-hover)]"
                  >
                    <div className="flex items-center gap-3">
                      <span className="font-mono text-[var(--tc-text-secondary)]">{src}</span>
                      <span className="text-[var(--tc-text-muted)]">→</span>
                      <span className="font-medium text-[var(--tc-text-primary)]">{dst}</span>
                    </div>
                    <button
                      type="button"
                      onClick={() => {
                        const next = { ...(config.glossary || {}) };
                        delete next[src];
                        onUpdateGlossary(next);
                      }}
                      className="rounded p-1 text-[var(--tc-text-muted)] hover:bg-[var(--tc-danger-soft)] hover:text-[var(--tc-danger)]"
                    >
                      <Trash2 className="h-3.5 w-3.5" />
                    </button>
                  </div>
                ))
              )}
            </div>
          </div>
        </div>
      )}
    </div>
  );
};
