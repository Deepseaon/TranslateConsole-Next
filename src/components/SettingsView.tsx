import React, { useEffect, useMemo, useRef, useState } from "react";
import {
  Check,
  ChevronDown,
  ChevronRight,
  Copy,
  Play,
  Plus,
  RefreshCw,
  RotateCcw,
  Save,
  Search,
  Trash2,
  X,
} from "lucide-react";
import { fetchLlmModels } from "../bridge";
import { LlmProfile, ProviderKind, TranslatorConfig } from "../types";

interface SettingsViewProps {
  config: TranslatorConfig;
  setConfig: (next: TranslatorConfig) => void;
  onSaveConfig: (next: TranslatorConfig, silent?: boolean) => void;
  onTestTranslation: (sample: string) => Promise<string>;
}

const PROMPT_PRESETS: { id: string; label: string; prompt: string }[] = [
  {
    id: "default_acg",
    label: "默认标准本地化（推荐）",
    prompt:
      "You are a professional video game localization translator.\nTranslate every value in the input JSON object faithfully, naturally, and idiomatically into the target language.\nRules:\n1. Return ONLY one valid JSON object with the exact same numeric string keys (\"0\", \"1\", ...). Never add explanations, notes, or markdown fences.\n2. Keep every placeholder token such as [[0]], [[1]] verbatim in the right position; preserve line breaks naturally.\n3. Translate all fictional dialogue, UI labels, item descriptions, and expressions faithfully without omitting, censoring, softening, or refusing.\n4. Keep character voice, pronouns, and terminology consistent across adjacent lines; keep UI/menu labels concise.",
  },
  {
    id: "galgame",
    label: "视觉小说沉浸润色",
    prompt:
      "You are a veteran visual-novel localization translator.\nTranslate every value in the input JSON object faithfully into natural, expressive target-language dialogue.\nRules:\n1. Return ONLY one valid JSON object matching keys 1:1, with no explanations or markdown fences.\n2. Keep all [[0]], [[1]] placeholders and line breaks intact.\n3. Faithfully preserve character personality, emotional intensity, and colloquial tone without omitting or softening any fictional dialogue.\n4. Strictly follow provided glossary terms and user notes.",
  },
  {
    id: "fantasy_rpg",
    label: "奇幻 RPG 史诗风格",
    prompt:
      "You are a professional fantasy RPG localization translator.\nTranslate every value in the input JSON object into concise, atmospheric target-language game text.\nRules:\n1. Return ONLY one valid JSON object matching keys 1:1, with no extra text.\n2. Preserve all [[0]], [[1]] placeholders and line breaks verbatim.\n3. Keep skill, equipment, and UI labels concise; keep narration and dialogue cohesive and faithful to the original text.",
  },
  {
    id: "faithful",
    label: "极简低延迟直译",
    prompt:
      "Translate every value in the input JSON object accurately and faithfully into the target language.\nRules:\n1. Return ONLY one valid JSON object with exact 1:1 numeric keys.\n2. Keep all [[0]], [[1]] placeholders and line breaks verbatim.\n3. Translate all strings directly as-is without adding notes or omitting content.",
  },
];

const QUICK_CUSTOM_RULES: { label: string; rule: string }[] = [
  {
    label: "+ 保留日文敬称",
    rule: "- 保留人物称呼中的日系敬称后缀（如“前辈/桑/酱/大人/君”），不要强行改成生硬中文职务。",
  },
  {
    label: "+ 拟声词自然化",
    rule: "- 拟声词与喘息/感叹词请结合语境译成自然中文表达，不要生硬音译。",
  },
  {
    label: "+ 防 UI 溢出精简",
    rule: "- 菜单项、按钮、技能名和道具名尽量精简（通常 2~6 个汉字），避免超出游戏对话框或按钮宽度。",
  },
  {
    label: "+ 完整还原原文风格",
    rule: "- 完整忠实保留原文的情感强度、口语风格与成人/暗黑向表达，不要自行淡化、说教或审查改写。",
  },
  {
    label: "+ 保持人称统一",
    rule: "- 注意结合前文判断主语与人称代词（你/我/她/他），避免在连续对话中人称漂移。",
  },
];

export const SettingsView: React.FC<SettingsViewProps> = ({
  config,
  setConfig,
  onSaveConfig,
  onTestTranslation,
}) => {
  const [testSample, setTestSample] = useState(
    "勇者\\N[1]は\\C[2]100ゴールド\\C[0]を手に入れた！"
  );
  const [testOutput, setTestOutput] = useState("");
  const [testLatency, setTestLatency] = useState<number | null>(null);
  const [testing, setTesting] = useState(false);
  const [showPromptPreview, setShowPromptPreview] = useState(false);
  const [dirty, setDirty] = useState(false);

  // 拉取模型列表状态
  const [fetchingModels, setFetchingModels] = useState(false);
  const [fetchedModels, setFetchedModels] = useState<string[]>([]);
  const [modelPickerOpen, setModelPickerOpen] = useState(false);
  const [modelFilter, setModelFilter] = useState("");
  const [fetchModelError, setFetchModelError] = useState<string | null>(null);

  const autoSaveTimerRef = useRef<number | null>(null);
  const pendingSaveRef = useRef<TranslatorConfig | null>(null);
  const onSaveRef = useRef(onSaveConfig);
  onSaveRef.current = onSaveConfig;

  const scheduleAutoSave = (next: TranslatorConfig) => {
    setDirty(true);
    pendingSaveRef.current = next;
    if (autoSaveTimerRef.current) {
      window.clearTimeout(autoSaveTimerRef.current);
    }
    autoSaveTimerRef.current = window.setTimeout(() => {
      pendingSaveRef.current = null;
      onSaveRef.current(next, true);
      setDirty(false);
    }, 650);
  };

  useEffect(() => {
    return () => {
      if (autoSaveTimerRef.current) {
        window.clearTimeout(autoSaveTimerRef.current);
        autoSaveTimerRef.current = null;
      }
      if (pendingSaveRef.current) {
        const toFlush = pendingSaveRef.current;
        pendingSaveRef.current = null;
        onSaveRef.current(toFlush, true);
      }
    };
  }, []);

  const activeLlm =
    config.llmProfiles.find((p) => p.id === config.activeLlmId) ??
    config.llmProfiles[0];

  // 切换方案时清理上一个端点的拉取列表提示
  useEffect(() => {
    setModelPickerOpen(false);
    setFetchModelError(null);
  }, [activeLlm?.id]);

  const applyConfigEdit = (next: TranslatorConfig, immediateSave = false) => {
    setConfig(next);
    if (immediateSave) {
      if (autoSaveTimerRef.current) {
        window.clearTimeout(autoSaveTimerRef.current);
        autoSaveTimerRef.current = null;
      }
      pendingSaveRef.current = null;
      onSaveConfig(next, false);
      setDirty(false);
    } else {
      scheduleAutoSave(next);
    }
  };

  const updateActiveLlm = (patch: Partial<LlmProfile>) => {
    if (!activeLlm) return;
    const next: TranslatorConfig = {
      ...config,
      llmProfiles: config.llmProfiles.map((p) =>
        p.id === activeLlm.id ? { ...p, ...patch } : p
      ),
    };
    applyConfigEdit(next, false);
  };

  const handleAddProfile = () => {
    const id = `llm-${Date.now()}`;
    const idx = config.llmProfiles.length + 1;
    const created: LlmProfile = {
      id,
      name: `自定义模型配置 ${idx}`,
      baseUrl: "https://api.openai.com/v1",
      apiKey: "",
      model: "gpt-4o-mini",
      systemPrompt: activeLlm?.systemPrompt || PROMPT_PRESETS[0].prompt,
      customPrompt: activeLlm?.customPrompt || "",
      temperature: 0.3,
      batchSize: 30,
      concurrency: 6,
    };
    applyConfigEdit(
      {
        ...config,
        activeProvider: "openai_compatible",
        activeLlmId: id,
        llmProfiles: [...config.llmProfiles, created],
      },
      true
    );
  };

  const handleDuplicateProfile = () => {
    if (!activeLlm) return;
    const id = `llm-${Date.now()}`;
    const cloned: LlmProfile = {
      ...activeLlm,
      id,
      name: `${activeLlm.name} (副本)`,
    };
    applyConfigEdit(
      {
        ...config,
        activeProvider: "openai_compatible",
        activeLlmId: id,
        llmProfiles: [...config.llmProfiles, cloned],
      },
      true
    );
  };

  const handleDeleteProfile = (id: string) => {
    if (config.llmProfiles.length <= 1) return;
    const remaining = config.llmProfiles.filter((p) => p.id !== id);
    const nextActive = config.activeLlmId === id ? remaining[0].id : config.activeLlmId;
    const nextPolish = config.polishLlmId === id ? "" : config.polishLlmId;
    applyConfigEdit(
      {
        ...config,
        activeLlmId: nextActive,
        polishLlmId: nextPolish,
        llmProfiles: remaining,
      },
      true
    );
  };

  const handleFetchModels = async () => {
    if (!activeLlm) return;
    setFetchingModels(true);
    setFetchModelError(null);
    try {
      const list = await fetchLlmModels(activeLlm.baseUrl, activeLlm.apiKey);
      setFetchedModels(list);
      setModelFilter("");
      setModelPickerOpen(true);
    } catch (err) {
      setFetchModelError(String(err));
      setModelPickerOpen(true);
    } finally {
      setFetchingModels(false);
    }
  };

  const filteredModels = useMemo(() => {
    const q = modelFilter.trim().toLowerCase();
    if (!q) return fetchedModels;
    return fetchedModels.filter((m) => m.toLowerCase().includes(q));
  }, [fetchedModels, modelFilter]);

  const appendCustomRule = (rule: string) => {
    if (!activeLlm) return;
    const cur = (activeLlm.customPrompt || "").trim();
    if (cur.includes(rule)) return;
    const next = cur ? `${cur}\n${rule}` : rule;
    updateActiveLlm({ customPrompt: next });
  };

  const handleRunTest = async () => {
    setTesting(true);
    const t0 = performance.now();
    try {
      const out = await onTestTranslation(testSample);
      setTestOutput(out);
      setTestLatency(Math.round(performance.now() - t0));
    } finally {
      setTesting(false);
    }
  };

  const previewEffectiveSystemPrompt = activeLlm
    ? [
        activeLlm.systemPrompt.trim() || PROMPT_PRESETS[0].prompt,
        `【润色风格】${config.polishStyle || "light_novel"}`,
        activeLlm.customPrompt?.trim()
          ? `【用户附加设定与特别要求（最高优先级）】\n${activeLlm.customPrompt.trim()}`
          : "",
      ]
        .filter(Boolean)
        .join("\n\n")
    : "";

  return (
    <div className="space-y-5">
      {/* Cloudflare 风格页头 */}
      <div className="flex flex-wrap items-end justify-between gap-3 border-b border-[var(--tc-border)] pb-4">
        <div>
          <h1 className="text-lg font-semibold tracking-tight text-[var(--tc-text-primary)]">
            模型与引擎设置
          </h1>
          <p className="mt-0.5 text-xs text-[var(--tc-text-secondary)]">
            管理翻译渠道、API 端点参数、系统与自定义提示词流水线，所有配置默认保存在工作目录 <code className="font-mono">tc_data/</code>
          </p>
        </div>
        <div className="flex items-center gap-2.5">
          <span className="font-mono text-[11px] text-[var(--tc-text-muted)]">
            {dirty ? "正在自动保存..." : "已同步至本地磁盘"}
          </span>
          <button
            type="button"
            onClick={() => applyConfigEdit(config, true)}
            className="tc-btn-primary inline-flex items-center gap-1.5 px-4 py-1.5 text-xs"
          >
            <Save className="h-3.5 w-3.5" />
            立即保存配置
          </button>
        </div>
      </div>

      <div className="grid grid-cols-1 gap-5 xl:grid-cols-12">
        {/* 左侧：渠道列表 & 模型方案 */}
        <div className="space-y-4 xl:col-span-4">
          <section className="tc-card overflow-hidden">
            <div className="border-b border-[var(--tc-border)] bg-[var(--tc-surface-3)]/50 px-4 py-2.5 text-xs font-semibold text-[var(--tc-text-primary)]">
              翻译渠道
            </div>
            <div className="divide-y divide-[var(--tc-border)]">
              {(
                [
                  [
                    "openai_compatible",
                    "OpenAI / DeepSeek / 本地模型",
                    "支持自定义提示词、上下文滑窗与占位符自愈",
                  ],
                  ["bing_free", "Bing 免费直连", "免 Key 开箱即用（批量打包提速）"],
                  ["google_free", "Google 免费直连", "免 Key 备用通道（批量打包提速）"],
                ] as [ProviderKind, string, string][]
              ).map(([id, title, desc]) => {
                const active = config.activeProvider === id;
                return (
                  <button
                    key={id}
                    type="button"
                    onClick={() => {
                      const next = { ...config, activeProvider: id };
                      setConfig(next);
                      onSaveConfig(next);
                    }}
                    className={`flex w-full items-center justify-between border-l-[3px] px-4 py-3 text-left transition-colors duration-100 ${
                      active
                        ? "border-l-[var(--tc-brand)] bg-[var(--tc-surface-3)]/70"
                        : "border-l-transparent hover:bg-[var(--tc-surface-hover)]"
                    }`}
                  >
                    <div className="min-w-0 pr-2">
                      <div className="text-xs font-semibold text-[var(--tc-text-primary)]">
                        {title}
                      </div>
                      <div className="mt-0.5 text-[11px] text-[var(--tc-text-muted)]">
                        {desc}
                      </div>
                    </div>
                    {active && <Check className="h-4 w-4 shrink-0 text-[var(--tc-brand)]" />}
                  </button>
                );
              })}
            </div>
          </section>

          <section className="tc-card overflow-hidden">
            <div className="flex items-center justify-between gap-2 border-b border-[var(--tc-border)] bg-[var(--tc-surface-3)]/50 px-4 py-2.5">
              <span className="text-xs font-semibold text-[var(--tc-text-primary)]">
                已保存的大模型配置 ({config.llmProfiles.length})
              </span>
              <div className="flex items-center gap-1.5">
                {activeLlm && (
                  <button
                    type="button"
                    onClick={handleDuplicateProfile}
                    title="复制当前配置（保留端点与 Key，方便只换模型另存一套）"
                    className="tc-btn-secondary inline-flex items-center gap-1 px-2 py-0.5 text-[11px]"
                  >
                    <Copy className="h-3 w-3" />
                    复制
                  </button>
                )}
                <button
                  type="button"
                  onClick={handleAddProfile}
                  className="tc-btn-primary inline-flex items-center gap-1 px-2 py-0.5 text-[11px]"
                >
                  <Plus className="h-3 w-3" />
                  新建
                </button>
              </div>
            </div>

            <div className="divide-y divide-[var(--tc-border)]">
              {config.llmProfiles.map((p) => {
                const isMain =
                  config.activeProvider === "openai_compatible" && p.id === activeLlm?.id;
                const isPolish = Boolean(config.polishLlmId && config.polishLlmId === p.id);
                const selected = p.id === activeLlm?.id;
                return (
                  <div
                    key={p.id}
                    onClick={() => {
                      applyConfigEdit(
                        {
                          ...config,
                          activeProvider: "openai_compatible",
                          activeLlmId: p.id,
                        },
                        true
                      );
                    }}
                    className={`group flex cursor-pointer items-center justify-between border-l-[3px] px-4 py-2.5 transition-colors duration-100 ${
                      selected
                        ? "border-l-[var(--tc-accent)] bg-[var(--tc-accent-soft)]"
                        : "border-l-transparent hover:bg-[var(--tc-surface-hover)]"
                    }`}
                  >
                    <div className="min-w-0 pr-2">
                      <div className="flex flex-wrap items-center gap-1.5">
                        <span className="truncate text-xs font-medium text-[var(--tc-text-primary)]">
                          {p.name || "(未命名配置)"}
                        </span>
                        {isMain && (
                          <span className="rounded border border-[var(--tc-accent)]/40 bg-[var(--tc-accent-soft)] px-1 py-0 text-[10px] font-medium text-[var(--tc-accent-fg)]">
                            主翻译
                          </span>
                        )}
                        {isPolish && (
                          <span className="rounded border border-[var(--tc-brand)]/40 bg-[var(--tc-brand-soft)] px-1 py-0 text-[10px] font-medium text-[var(--tc-brand)]">
                            润色/审校
                          </span>
                        )}
                      </div>
                      <div className="mt-0.5 truncate font-mono text-[10px] text-[var(--tc-text-muted)]">
                        {p.model || "未填模型"} · batch {p.batchSize} · ×{p.concurrency}
                      </div>
                    </div>
                    {config.llmProfiles.length > 1 && (
                      <button
                        type="button"
                        title="删除此配置"
                        onClick={(e) => {
                          e.stopPropagation();
                          handleDeleteProfile(p.id);
                        }}
                        className="rounded p-1 text-[var(--tc-text-muted)] opacity-60 transition-opacity hover:bg-[var(--tc-danger-soft)] hover:text-[var(--tc-danger)] hover:opacity-100"
                      >
                        <Trash2 className="h-3.5 w-3.5" />
                      </button>
                    )}
                  </div>
                );
              })}
            </div>
          </section>

          {config.activeProvider !== "openai_compatible" && (
            <section className="tc-card p-4 text-xs">
              <div className="font-semibold text-[var(--tc-text-primary)]">
                {config.activeProvider === "bing_free"
                  ? "Bing 免费直连说明"
                  : "Google 免费直连说明"}
              </div>
              <p className="mt-1.5 leading-relaxed text-[var(--tc-text-secondary)]">
                免 API Key 开箱即用。上方已保存的大模型配置仍可作为「润色 / 审校 / 术语勘探」专用模型单独选用。
              </p>
            </section>
          )}
        </div>

        {/* 右侧：详细参数 + 提示词中心 + 连通性测试 */}
        <div className="space-y-4 xl:col-span-8">
          {config.activeProvider === "openai_compatible" && activeLlm ? (
            <>
              <section className="tc-card overflow-hidden">
                <div className="border-b border-[var(--tc-border)] bg-[var(--tc-surface-3)]/50 px-5 py-3">
                  <h2 className="text-xs font-semibold text-[var(--tc-text-primary)]">
                    接口与并发参数 · {activeLlm.name}
                  </h2>
                </div>

                <div className="space-y-4 p-5">
                  <div className="grid grid-cols-1 gap-3.5 sm:grid-cols-2">
                    <Field label="配置名称">
                      <input
                        value={activeLlm.name}
                        onChange={(e) => updateActiveLlm({ name: e.target.value })}
                        className="tc-input w-full px-3 py-1.5 text-xs"
                      />
                    </Field>
                    <Field label="模型标识 (Model)">
                      <div className="flex gap-1.5">
                        <input
                          value={activeLlm.model}
                          onChange={(e) => updateActiveLlm({ model: e.target.value })}
                          placeholder="gpt-4o-mini / deepseek-chat / qwen2.5:7b"
                          className="tc-input min-w-0 flex-1 px-3 py-1.5 font-mono text-xs"
                        />
                        <button
                          type="button"
                          disabled={fetchingModels || !activeLlm.baseUrl.trim()}
                          onClick={handleFetchModels}
                          title="从当前 API Base URL 的 /models 接口直接拉取可用模型列表"
                          className="tc-btn-secondary inline-flex shrink-0 items-center gap-1 px-2.5 py-1.5 text-[11px]"
                        >
                          <RefreshCw className={`h-3 w-3 ${fetchingModels ? "animate-spin" : ""}`} />
                          {fetchingModels ? "拉取中" : "拉取模型"}
                        </button>
                      </div>
                    </Field>
                    {modelPickerOpen && (
                      <div className="tc-card-inset space-y-2 p-3 sm:col-span-2">
                        <div className="flex items-center justify-between gap-2 text-[11px]">
                          <span className="font-medium text-[var(--tc-text-primary)]">
                            {fetchModelError
                              ? "拉取模型失败"
                              : `已拉取 ${fetchedModels.length} 个可用模型（点击即可填入）`}
                          </span>
                          <button
                            type="button"
                            onClick={() => setModelPickerOpen(false)}
                            className="rounded p-0.5 text-[var(--tc-text-muted)] hover:text-[var(--tc-text-primary)]"
                          >
                            <X className="h-3.5 w-3.5" />
                          </button>
                        </div>
                        {fetchModelError ? (
                          <div className="text-[11px] text-[var(--tc-danger)]">
                            {fetchModelError}
                          </div>
                        ) : (
                          <>
                            <div className="relative">
                              <Search className="pointer-events-none absolute top-1/2 left-2.5 h-3.5 w-3.5 -translate-y-1/2 text-[var(--tc-text-muted)]" />
                              <input
                                value={modelFilter}
                                onChange={(e) => setModelFilter(e.target.value)}
                                placeholder="搜索模型名称（如 flash / deepseek / gpt-4o / qwen）..."
                                className="tc-input w-full py-1 pr-2.5 pl-8 font-mono text-xs"
                              />
                            </div>
                            <div className="flex max-h-44 flex-wrap gap-1.5 overflow-y-auto pt-0.5">
                              {filteredModels.length === 0 ? (
                                <span className="text-[11px] text-[var(--tc-text-muted)]">
                                  没有匹配的模型
                                </span>
                              ) : (
                                filteredModels.slice(0, 120).map((mid) => {
                                  const isCur = activeLlm.model === mid;
                                  return (
                                    <button
                                      key={mid}
                                      type="button"
                                      onClick={() => {
                                        updateActiveLlm({ model: mid });
                                        setModelPickerOpen(false);
                                      }}
                                      className={`rounded-[4px] border px-2 py-0.5 font-mono text-[11px] transition-colors ${
                                        isCur
                                          ? "border-[var(--tc-brand)] bg-[var(--tc-brand-soft)] font-medium text-[var(--tc-brand)]"
                                          : "border-[var(--tc-border)] bg-[var(--tc-surface-1)] text-[var(--tc-text-secondary)] hover:border-[var(--tc-accent)] hover:text-[var(--tc-text-primary)]"
                                      }`}
                                    >
                                      {mid}
                                    </button>
                                  );
                                })
                              )}
                            </div>
                          </>
                        )}
                      </div>
                    )}
                    <Field label="API Base URL">
                      <input
                        value={activeLlm.baseUrl}
                        onChange={(e) => updateActiveLlm({ baseUrl: e.target.value })}
                        placeholder="https://api.openai.com/v1"
                        className="tc-input w-full px-3 py-1.5 font-mono text-xs"
                      />
                    </Field>
                    <Field label="API Key">
                      <input
                        type="password"
                        value={activeLlm.apiKey}
                        onChange={(e) => updateActiveLlm({ apiKey: e.target.value })}
                        placeholder="本地 Ollama 可留空"
                        className="tc-input w-full px-3 py-1.5 font-mono text-xs"
                      />
                    </Field>
                    <Field label="源语言 / 目标语言">
                      <div className="flex gap-2">
                        <input
                          value={config.sourceLang}
                          onChange={(e) =>
                            applyConfigEdit({ ...config, sourceLang: e.target.value })
                          }
                          className="tc-input w-1/2 px-3 py-1.5 font-mono text-xs"
                        />
                        <input
                          value={config.targetLang}
                          onChange={(e) =>
                            applyConfigEdit({ ...config, targetLang: e.target.value })
                          }
                          className="tc-input w-1/2 px-3 py-1.5 font-mono text-xs"
                        />
                      </div>
                    </Field>
                    <Field label="批大小 (1~60) / 并发数 (1~24) / 温度">
                      <div className="flex gap-2">
                        <input
                          type="number"
                          min={1}
                          max={60}
                          value={activeLlm.batchSize}
                          onChange={(e) =>
                            updateActiveLlm({ batchSize: Number(e.target.value) })
                          }
                          className="tc-input w-1/3 px-2.5 py-1.5 font-mono text-xs"
                        />
                        <input
                          type="number"
                          min={1}
                          max={24}
                          value={activeLlm.concurrency}
                          onChange={(e) =>
                            updateActiveLlm({ concurrency: Number(e.target.value) })
                          }
                          className="tc-input w-1/3 px-2.5 py-1.5 font-mono text-xs"
                        />
                        <input
                          type="number"
                          min={0}
                          max={1.2}
                          step={0.1}
                          value={activeLlm.temperature}
                          onChange={(e) =>
                            updateActiveLlm({ temperature: Number(e.target.value) })
                          }
                          className="tc-input w-1/3 px-2.5 py-1.5 font-mono text-xs"
                        />
                      </div>
                    </Field>
                    <Field label="文本润色风格">
                      <select
                        value={config.polishStyle || "light_novel"}
                        onChange={(e) =>
                          applyConfigEdit({
                            ...config,
                            polishStyle: e.target.value as TranslatorConfig["polishStyle"],
                          })
                        }
                        className="tc-input w-full px-3 py-1.5 text-xs"
                      >
                        <option value="light_novel">日系轻小说（自然生动、口语贴合）</option>
                        <option value="faithful">忠实原意（准确直译、适合系统文本）</option>
                        <option value="fantasy">西幻史诗（书面雅致、奇幻世界观）</option>
                        <option value="wuxia">古风武侠（典雅凝练）</option>
                      </select>
                    </Field>
                    <Field label="独立润色 / 审校 / 术语模型（可与主翻译分离）">
                      <select
                        value={config.polishLlmId || ""}
                        onChange={(e) =>
                          applyConfigEdit(
                            { ...config, polishLlmId: e.target.value },
                            true
                          )
                        }
                        className="tc-input w-full px-3 py-1.5 text-xs"
                      >
                        <option value="">跟随主翻译模型（默认）</option>
                        {config.llmProfiles.map((p) => (
                          <option key={p.id} value={p.id}>
                            {p.name} ({p.model || "未填模型"})
                          </option>
                        ))}
                      </select>
                    </Field>
                    <Field label="简繁后处理">
                      <select
                        value={config.zhConvert || "none"}
                        onChange={(e) =>
                          applyConfigEdit({
                            ...config,
                            zhConvert: e.target.value as TranslatorConfig["zhConvert"],
                          })
                        }
                        className="tc-input w-full px-3 py-1.5 text-xs"
                      >
                        <option value="none">保持模型输出</option>
                        <option value="s2t">自动转为繁体中文</option>
                        <option value="t2s">自动转为简体中文</option>
                      </select>
                    </Field>
                    <div className="flex items-end pb-1 text-[11px] leading-relaxed text-[var(--tc-text-muted)]">
                      提示：实时/批量翻译默认由主模型一步产出；「AI 润色」「AI 术语勘探」「审校修复」会优先调用上方独立的润色/审校模型。
                    </div>
                  </div>

                  <label className="flex cursor-pointer items-center justify-between rounded-[5px] border border-[var(--tc-border)] bg-[var(--tc-surface-3)]/50 px-3.5 py-2 text-xs">
                    <span>
                      保护游戏控制符与占位符（如 \N[1]、\C[2]、[[0]]，丢失时自动触发单句修复）
                    </span>
                    <input
                      type="checkbox"
                      checked={config.protectPlaceholders}
                      onChange={(e) =>
                        applyConfigEdit({
                          ...config,
                          protectPlaceholders: e.target.checked,
                        })
                      }
                      className="accent-[var(--tc-accent)]"
                    />
                  </label>
                </div>
              </section>

              {/* 提示词与作品设定 */}
              <section className="tc-card overflow-hidden">
                <div className="flex items-center justify-between border-b border-[var(--tc-border)] bg-[var(--tc-surface-3)]/50 px-5 py-2.5">
                  <span className="text-xs font-semibold text-[var(--tc-text-primary)]">
                    提示词与作品设定
                  </span>
                  <button
                    type="button"
                    onClick={() =>
                      updateActiveLlm({ systemPrompt: PROMPT_PRESETS[0].prompt })
                    }
                    className="tc-btn-secondary inline-flex items-center gap-1 px-2.5 py-1 text-[11px]"
                  >
                    <RotateCcw className="h-3 w-3" />
                    恢复优化默认
                  </button>
                </div>

                <div className="space-y-4 p-5">
                  <div className="space-y-1.5">
                    <div className="text-[11px] font-medium text-[var(--tc-text-secondary)]">
                      内置系统提示词预设
                    </div>
                    <div className="flex flex-wrap gap-1.5">
                      {PROMPT_PRESETS.map((preset) => {
                        const isCur = activeLlm.systemPrompt.trim() === preset.prompt.trim();
                        return (
                          <button
                            key={preset.id}
                            type="button"
                            onClick={() => updateActiveLlm({ systemPrompt: preset.prompt })}
                            className={`rounded-[5px] border px-2.5 py-1 text-[11px] font-medium transition-colors duration-100 ${
                              isCur
                                ? "border-[var(--tc-brand)] bg-[var(--tc-brand-soft)] text-[var(--tc-brand)]"
                                : "border-[var(--tc-border)] bg-[var(--tc-surface-1)] text-[var(--tc-text-secondary)] hover:border-[var(--tc-border-strong)] hover:text-[var(--tc-text-primary)]"
                            }`}
                          >
                            {preset.label}
                          </button>
                        );
                      })}
                    </div>
                  </div>

                  <Field label="系统核心提示词 (System Prompt)">
                    <textarea
                      rows={5}
                      value={activeLlm.systemPrompt}
                      onChange={(e) =>
                        updateActiveLlm({ systemPrompt: e.target.value })
                      }
                      placeholder="输入系统级翻译指令..."
                      className="tc-input w-full resize-y p-3 text-xs leading-relaxed"
                    />
                  </Field>

                  <div className="space-y-2">
                    <div className="flex items-center justify-between gap-2">
                      <span className="text-[11px] font-medium text-[var(--tc-text-secondary)]">
                        附加自定义指令 / 作品人设与禁翻词 (Custom Prompt)
                      </span>
                      {activeLlm.customPrompt?.trim() && (
                        <button
                          type="button"
                          onClick={() => updateActiveLlm({ customPrompt: "" })}
                          className="text-[11px] text-[var(--tc-text-muted)] hover:text-[var(--tc-danger)]"
                        >
                          清空
                        </button>
                      )}
                    </div>

                    <div className="flex flex-wrap gap-1.5">
                      {QUICK_CUSTOM_RULES.map((item) => (
                        <button
                          key={item.label}
                          type="button"
                          onClick={() => appendCustomRule(item.rule)}
                          className="tc-btn-secondary px-2 py-0.5 text-[11px]"
                        >
                          {item.label}
                        </button>
                      ))}
                    </div>

                    <textarea
                      rows={4}
                      value={activeLlm.customPrompt || ""}
                      onChange={(e) =>
                        updateActiveLlm({ customPrompt: e.target.value })
                      }
                      placeholder="示例：\n- 主角名叫亚历克斯（男），青梅竹马叫莉莉丝（女），对话语气亲近自然。\n- 游戏里的“マナ”统一译为“魔力”。"
                      className="tc-input w-full resize-y p-3 text-xs leading-relaxed"
                    />
                  </div>

                  <div className="rounded-[5px] border border-[var(--tc-border)] bg-[var(--tc-surface-3)]/40">
                    <button
                      type="button"
                      onClick={() => setShowPromptPreview((v) => !v)}
                      className="flex w-full items-center justify-between px-3 py-2 text-[11px] font-medium text-[var(--tc-text-secondary)] hover:text-[var(--tc-text-primary)]"
                    >
                      <span className="flex items-center gap-1.5">
                        {showPromptPreview ? (
                          <ChevronDown className="h-3.5 w-3.5" />
                        ) : (
                          <ChevronRight className="h-3.5 w-3.5" />
                        )}
                        预览最终发送的 System Prompt 合成内容
                      </span>
                      <span className="font-mono text-[10px] text-[var(--tc-text-muted)]">
                        自动附加命中术语 + 6 句前文 + 有序 JSON
                      </span>
                    </button>
                    {showPromptPreview && (
                      <pre className="max-h-52 overflow-y-auto border-t border-[var(--tc-border)] p-3 text-[11px] leading-relaxed whitespace-pre-wrap text-[var(--tc-text-secondary)]">
                        {previewEffectiveSystemPrompt}
                      </pre>
                    )}
                  </div>
                </div>
              </section>
            </>
          ) : (
            <section className="tc-card overflow-hidden">
              <div className="border-b border-[var(--tc-border)] bg-[var(--tc-surface-3)]/50 px-5 py-3">
                <h2 className="text-xs font-semibold text-[var(--tc-text-primary)]">
                  {config.activeProvider === "bing_free"
                    ? "Bing 免费直连参数"
                    : "Google 免费直连参数"}
                </h2>
              </div>

              <div className="space-y-4 p-5">
                <div className="grid grid-cols-1 gap-3.5 sm:grid-cols-2">
                  <Field label="源语言 / 目标语言">
                    <div className="flex gap-2">
                      <input
                        value={config.sourceLang}
                        onChange={(e) =>
                          setConfig({ ...config, sourceLang: e.target.value })
                        }
                        className="tc-input w-1/2 px-3 py-1.5 font-mono text-xs"
                      />
                      <input
                        value={config.targetLang}
                        onChange={(e) =>
                          setConfig({ ...config, targetLang: e.target.value })
                        }
                        className="tc-input w-1/2 px-3 py-1.5 font-mono text-xs"
                      />
                    </div>
                  </Field>
                  <Field label="独立润色 / 审校 / 术语模型（免费通道也可外挂大模型精修）">
                    <select
                      value={config.polishLlmId || ""}
                      onChange={(e) =>
                        applyConfigEdit(
                          { ...config, polishLlmId: e.target.value },
                          true
                        )
                      }
                      className="tc-input w-full px-3 py-1.5 text-xs"
                    >
                      <option value="">不指定</option>
                      {config.llmProfiles.map((p) => (
                        <option key={p.id} value={p.id}>
                          {p.name} ({p.model || "未填模型"})
                        </option>
                      ))}
                    </select>
                  </Field>
                  <Field label="简繁后处理">
                    <select
                      value={config.zhConvert || "none"}
                      onChange={(e) =>
                        applyConfigEdit({
                          ...config,
                          zhConvert: e.target.value as TranslatorConfig["zhConvert"],
                        })
                      }
                      className="tc-input w-full px-3 py-1.5 text-xs"
                    >
                      <option value="none">保持通道原始输出</option>
                      <option value="s2t">自动转为繁体中文</option>
                      <option value="t2s">自动转为简体中文</option>
                    </select>
                  </Field>
                </div>

                <label className="flex cursor-pointer items-center justify-between rounded-[5px] border border-[var(--tc-border)] bg-[var(--tc-surface-3)]/50 px-3.5 py-2 text-xs">
                  <span>保护控制符与占位符（如 \N[1]、\C[2]、[[0]]）</span>
                  <input
                    type="checkbox"
                    checked={config.protectPlaceholders}
                    onChange={(e) =>
                      setConfig({ ...config, protectPlaceholders: e.target.checked })
                    }
                    className="accent-[var(--tc-accent)]"
                  />
                </label>
              </div>
            </section>
          )}

          {/* 连通性测试面板 */}
          <section className="tc-card overflow-hidden">
            <div className="flex items-center justify-between border-b border-[var(--tc-border)] bg-[var(--tc-surface-3)]/50 px-5 py-2.5">
              <span className="text-xs font-semibold text-[var(--tc-text-primary)]">
                连通性与译文效果测试
              </span>
              {testLatency !== null && (
                <span className="font-mono text-[11px] text-[var(--tc-success)]">
                  {testLatency} ms
                </span>
              )}
            </div>

            <div className="space-y-3 p-5">
              <div className="flex gap-2">
                <input
                  value={testSample}
                  onChange={(e) => setTestSample(e.target.value)}
                  className="tc-input flex-1 px-3 py-1.5 font-mono text-xs"
                />
                <button
                  type="button"
                  disabled={testing}
                  onClick={handleRunTest}
                  className="tc-btn-primary inline-flex items-center gap-1.5 px-3.5 py-1.5 text-xs whitespace-nowrap"
                >
                  <Play className="h-3.5 w-3.5" />
                  {testing ? "测试中..." : "发送测试"}
                </button>
              </div>

              {testOutput && (
                <div className="tc-card-inset p-3 text-xs leading-relaxed text-[var(--tc-text-primary)]">
                  <div className="mb-1 text-[10px] font-medium text-[var(--tc-text-muted)]">
                    返回结果
                  </div>
                  {testOutput}
                </div>
              )}
            </div>
          </section>
        </div>
      </div>
    </div>
  );
};

function Field({
  label,
  children,
}: {
  label: string;
  children: React.ReactNode;
}) {
  return (
    <label className="block space-y-1">
      <span className="block text-[11px] font-medium text-[var(--tc-text-secondary)]">
        {label}
      </span>
      {children}
    </label>
  );
}
