import React, { useDeferredValue, useEffect, useMemo, useState } from "react";
import {
  Activity,
  BookmarkPlus,
  Compass,
  ExternalLink,
  Flag,
  RefreshCw,
  Save,
  Search,
  ShieldAlert,
  Swords,
  Trash2,
} from "lucide-react";
import {
  launchExternalCe,
  listProcesses,
  memScanFirst,
  memScanNext,
  memWriteValue,
} from "../bridge";
import {
  MemScanResult,
  MemValueType,
  ModSnapshot,
  ProcessInfo,
} from "../types";

interface ModifierViewProps {
  connected: boolean;
  trackedPid?: number | null;
  snapshot: ModSnapshot | null;
  onRunMod: (
    method: string,
    params: Record<string, unknown>,
    label: string
  ) => void;
  onToast?: (kind: "info" | "success" | "warn" | "error", text: string) => void;
}

type ModSubTab = "combat" | "items" | "switches" | "explore" | "memscan";

interface PinnedMemAddress {
  address: string;
  label: string;
  type: MemValueType;
  value: string;
}

export const ModifierView: React.FC<ModifierViewProps> = ({
  connected,
  trackedPid,
  snapshot,
  onRunMod,
  onToast,
}) => {
  const [subTab, setSubTab] = useState<ModSubTab>("combat");
  const [showSafetyBanner, setShowSafetyBanner] = useState(true);

  const [godMode, setGodMode] = useState(false);
  const [oneHitKill, setOneHitKill] = useState(false);
  const [through, setThrough] = useState(false);
  const [noEncounter, setNoEncounter] = useState(false);
  const [speedVal, setSpeedVal] = useState(1);
  const [moveSpeed, setMoveSpeed] = useState(4);
  const [goldVal, setGoldVal] = useState(snapshot?.gold ?? 99999);

  useEffect(() => {
    if (snapshot?.gold !== undefined) {
      setGoldVal(snapshot.gold);
    }
    if (snapshot?.states) {
      setGodMode(snapshot.states.godMode);
      setOneHitKill(snapshot.states.oneHitKill);
      setThrough(snapshot.states.through);
      setNoEncounter(snapshot.states.noEncounter);
      setSpeedVal(snapshot.states.speed);
      setMoveSpeed(snapshot.states.moveSpeed);
    }
    setVarDrafts({});
  }, [snapshot]);

  const [swQuery, setSwQuery] = useState("");
  const [varQuery, setVarQuery] = useState("");
  const [itemQuery, setItemQuery] = useState("");
  const [mapQuery, setMapQuery] = useState("");
  const deferredSwQuery = useDeferredValue(swQuery);
  const deferredVarQuery = useDeferredValue(varQuery);
  const deferredItemQuery = useDeferredValue(itemQuery);
  const deferredMapQuery = useDeferredValue(mapQuery);

  const [varDrafts, setVarDrafts] = useState<Record<number, string>>({});
  const [actorStatKey, setActorStatKey] = useState<Record<number, string>>({});
  const [actorStatVal, setActorStatVal] = useState<Record<number, string>>({});
  const [teleportMapId, setTeleportMapId] = useState<number>(1);
  const [teleportX, setTeleportX] = useState<number>(0);
  const [teleportY, setTeleportY] = useState<number>(0);

  useEffect(() => {
    if (snapshot?.currentMap?.id) {
      setTeleportMapId((prev) => (prev > 1 ? prev : snapshot.currentMap!.id));
    } else if (snapshot?.maps && snapshot.maps.length > 0) {
      setTeleportMapId((prev) => (prev > 0 ? prev : snapshot.maps![0].id));
    }
  }, [snapshot?.currentMap?.id, snapshot?.maps?.length]);

  const [itemCategory, setItemCategory] = useState<"all" | "item" | "weapon" | "armor">("all");
  const [manualSwId, setManualSwId] = useState(1);
  const [manualSwVal, setManualSwVal] = useState(true);
  const [manualVarId, setManualVarId] = useState(1);
  const [manualVarVal, setManualVarVal] = useState(100);
  const [selfLetter, setSelfLetter] = useState<"A" | "B" | "C" | "D">("A");

  const [cePath, setCePath] = useState("C:\\Program Files\\Cheat Engine\\Cheat Engine.exe");
  const [memProcesses, setMemProcesses] = useState<ProcessInfo[]>([]);
  const [memPid, setMemPid] = useState<number>(trackedPid ?? 0);
  const [memType, setMemType] = useState<MemValueType>("i32");
  const [memVal, setMemVal] = useState("100");
  const [memResult, setMemResult] = useState<MemScanResult | null>(null);
  const [writeEdits, setWriteEdits] = useState<Record<string, string>>({});
  const [pinnedAddrs, setPinnedAddrs] = useState<PinnedMemAddress[]>([]);

  useEffect(() => {
    if (trackedPid && memPid === 0) {
      setMemPid(trackedPid);
    }
  }, [trackedPid]);

  const filteredSwitches = useMemo(() => {
    if (!snapshot) return [];
    const q = deferredSwQuery.trim().toLowerCase();
    return snapshot.switches.filter(
      (s) => !q || String(s.id).includes(q) || s.name.toLowerCase().includes(q)
    );
  }, [snapshot, deferredSwQuery]);

  const filteredVars = useMemo(() => {
    if (!snapshot) return [];
    const q = deferredVarQuery.trim().toLowerCase();
    return snapshot.variables.filter(
      (v) => !q || String(v.id).includes(q) || v.name.toLowerCase().includes(q)
    );
  }, [snapshot, deferredVarQuery]);

  const filteredItems = useMemo(() => {
    if (!snapshot) return [];
    const all = [
      ...(snapshot.items || []).map((x) => ({ ...x, kind: x.kind ?? ("item" as const) })),
      ...(snapshot.weapons || []).map((x) => ({ ...x, kind: "weapon" as const })),
      ...(snapshot.armors || []).map((x) => ({ ...x, kind: "armor" as const })),
    ];
    const q = deferredItemQuery.trim().toLowerCase();
    return all.filter((it) => {
      if (itemCategory !== "all" && it.kind !== itemCategory) return false;
      if (!q) return true;
      return String(it.id).includes(q) || it.name.toLowerCase().includes(q);
    });
  }, [snapshot, deferredItemQuery, itemCategory]);

  const filteredMaps = useMemo(() => {
    if (!snapshot?.maps) return [];
    const q = deferredMapQuery.trim().toLowerCase();
    return snapshot.maps.filter(
      (m) => !q || String(m.id).includes(q) || m.name.toLowerCase().includes(q)
    );
  }, [snapshot?.maps, deferredMapQuery]);

  return (
    <div className="space-y-4">
      {/* Cloudflare 页面头部 + 下划线导航栏 */}
      <div className="border-b border-[var(--tc-border)]">
        <div className="flex flex-wrap items-end justify-between gap-3 pb-3">
          <div>
            <h1 className="text-lg font-semibold tracking-tight text-[var(--tc-text-primary)]">
              修改器面板
            </h1>
            <p className="mt-0.5 text-xs text-[var(--tc-text-secondary)]">
              通过脚本桥接实时读写角色属性、物品、开关变量与倍速，或使用进程内存扫描器
            </p>
          </div>
          <div className="flex flex-wrap items-center gap-2.5">
            {connected && snapshot?.sceneName && (
              <span className="rounded border border-[var(--tc-border)] bg-[var(--tc-surface-3)] px-2 py-0.5 font-mono text-[11px] text-[var(--tc-text-secondary)]">
                {snapshot.sceneName}
                {snapshot.currentMap
                  ? ` · Map#${snapshot.currentMap.id} (${snapshot.currentMap.x},${snapshot.currentMap.y})`
                  : ""}
              </span>
            )}
            <span className="inline-flex items-center gap-1.5 font-mono text-[11px] text-[var(--tc-text-secondary)]">
              <span
                className={`h-1.5 w-1.5 rounded-full ${
                  connected ? "bg-[var(--tc-success)]" : "bg-[var(--tc-text-muted)]"
                }`}
              />
              {connected ? "桥接在线" : "未连接游戏"}
            </span>
            <button
              type="button"
              disabled={!connected}
              onClick={() => onRunMod("mod.getSnapshot", {}, "同步游戏实时快照")}
              className="tc-btn-primary inline-flex items-center gap-1.5 px-3 py-1.5 text-xs"
            >
              <RefreshCw className="h-3.5 w-3.5" />
              同步实时快照
            </button>
          </div>
        </div>

        <div className="flex flex-wrap gap-6">
          {(
            [
              ["combat", "战斗与角色"],
              ["items", "物品与金币"],
              ["switches", "开关与变量"],
              ["explore", "探索与倍速"],
              ["memscan", "内存扫描 / CE"],
            ] as const
          ).map(([id, label]) => (
            <button
              key={id}
              type="button"
              onClick={() => setSubTab(id)}
              className={`border-b-2 pb-2.5 text-xs font-medium transition-colors duration-100 ${
                subTab === id
                  ? "border-[var(--tc-brand)] text-[var(--tc-text-primary)]"
                  : "border-transparent text-[var(--tc-text-secondary)] hover:text-[var(--tc-text-primary)]"
              }`}
            >
              {label}
            </button>
          ))}
        </div>
      </div>

      {showSafetyBanner && (
        <div className="flex items-center justify-between gap-3 rounded-[5px] border border-[var(--tc-border)] border-l-[3px] border-l-[var(--tc-warn)] bg-[var(--tc-surface-2)] px-4 py-2 text-xs text-[var(--tc-text-secondary)]">
          <div className="flex items-center gap-2">
            <ShieldAlert className="h-3.5 w-3.5 shrink-0 text-[var(--tc-warn)]" />
            <span>
              部分剧情向游戏的开关或独立开关直接影响事件分支，建议修改前先备份存档。
            </span>
          </div>
          <button
            type="button"
            onClick={() => setShowSafetyBanner(false)}
            className="shrink-0 text-[11px] font-medium text-[var(--tc-accent-fg)] hover:underline"
          >
            知道了
          </button>
        </div>
      )}

      {connected && snapshot && snapshot.ready === false && (
        <div className="flex items-center justify-between gap-3 rounded-[5px] border border-[var(--tc-border)] border-l-[3px] border-l-[var(--tc-accent)] bg-[var(--tc-surface-2)] px-4 py-2 text-xs text-[var(--tc-text-secondary)]">
          <span>
            当前游戏位于 <span className="font-mono font-medium text-[var(--tc-text-primary)]">{snapshot.sceneName || "标题界面"}</span>，尚未加载存档或队伍数据。请先进入游戏或读取存档后再点击「同步实时快照」（倍速/无敌/穿墙等全局开关可提前开启）。
          </span>
        </div>
      )}

      {/* 1. 战斗与角色 */}
      {subTab === "combat" && (
        <div className="space-y-4">
          <div className="grid grid-cols-1 gap-3 md:grid-cols-3">
            <ToggleCard
              title="无敌模式（HP 不减）"
              desc="锁定全队满血并免疫即死异常"
              active={godMode}
              disabled={!connected}
              onClick={() => {
                const next = !godMode;
                setGodMode(next);
                onRunMod("mod.setGodMode", { enabled: next }, `无敌模式 ${next ? "开启" : "关闭"}`);
              }}
            />
            <ToggleCard
              title="一击必杀"
              desc="敌方受到任意伤害立即归零"
              active={oneHitKill}
              disabled={!connected}
              onClick={() => {
                const next = !oneHitKill;
                setOneHitKill(next);
                onRunMod("mod.setOneHitKill", { enabled: next }, `一击必杀 ${next ? "开启" : "关闭"}`);
              }}
            />
            <button
              type="button"
              disabled={!connected}
              onClick={() => onRunMod("mod.recoverAll", {}, "全队状态恢复")}
              className="tc-card flex items-center justify-between p-4 text-left transition-colors duration-100 hover:border-[var(--tc-border-strong)] disabled:opacity-45"
            >
              <div>
                <div className="text-xs font-semibold text-[var(--tc-text-primary)]">
                  全队状态恢复
                </div>
                <div className="mt-0.5 text-[11px] text-[var(--tc-text-muted)]">
                  补满全体 HP / MP 并清除异常
                </div>
              </div>
              <Activity className="h-4 w-4 text-[var(--tc-success)]" />
            </button>
          </div>

          <section className="tc-card flex flex-wrap items-center justify-between gap-2.5 px-4 py-3 text-xs">
            <div className="flex items-center gap-2">
              <span className="font-semibold text-[var(--tc-text-primary)]">战斗与存档快捷指令</span>
              {snapshot?.inBattle && (
                <span className="rounded border border-[var(--tc-brand)]/40 bg-[var(--tc-brand-soft)] px-1.5 py-0.5 font-mono text-[10px] font-medium text-[var(--tc-brand)]">
                  战斗中
                </span>
              )}
            </div>
            <div className="flex flex-wrap items-center gap-2">
              <button
                type="button"
                disabled={!connected}
                onClick={() => onRunMod("mod.battleWin", {}, "战斗直接胜利")}
                className="tc-btn-primary inline-flex items-center gap-1.5 px-3 py-1.5 text-xs"
              >
                <Swords className="h-3.5 w-3.5" />
                战斗秒胜 (结算奖励)
              </button>
              <button
                type="button"
                disabled={!connected}
                onClick={() => onRunMod("mod.battleEscape", {}, "强制脱离战斗")}
                className="tc-btn-secondary inline-flex items-center gap-1.5 px-3 py-1.5 text-xs"
              >
                <Flag className="h-3.5 w-3.5" />
                强制逃跑
              </button>
              <button
                type="button"
                disabled={!connected}
                onClick={() => onRunMod("mod.openSave", {}, "强制呼出存档界面")}
                className="tc-btn-secondary inline-flex items-center gap-1.5 px-3 py-1.5 text-xs"
              >
                <Save className="h-3.5 w-3.5" />
                任意位置存档
              </button>
            </div>
          </section>

          <section className="tc-card overflow-hidden">
            <div className="flex items-center justify-between border-b border-[var(--tc-border)] bg-[var(--tc-surface-3)]/50 px-4 py-2.5">
              <h2 className="text-xs font-semibold text-[var(--tc-text-primary)]">队伍角色</h2>
              <span className="font-mono text-[11px] text-[var(--tc-text-muted)]">
                {snapshot ? `${snapshot.actors.length} 名角色` : "未同步快照"}
              </span>
            </div>

            {!snapshot || snapshot.actors.length === 0 ? (
              <div className="py-12 text-center text-xs text-[var(--tc-text-muted)]">
                {connected && snapshot?.ready === false
                  ? "当前处于标题界面，进入游戏或读档后点击「同步实时快照」即可管理队伍角色。"
                  : "请先连接游戏并点击“同步实时快照”以加载队伍数据。"}
              </div>
            ) : (
              <div className="grid grid-cols-1 divide-y divide-[var(--tc-border)] md:grid-cols-2 md:divide-x">
                {snapshot.actors.map((actor) => {
                  const hpPct = actor.mhp > 0 ? Math.min(100, Math.round((actor.hp / actor.mhp) * 100)) : 0;
                  const mpPct = actor.mmp > 0 ? Math.min(100, Math.round((actor.mp / actor.mmp) * 100)) : 0;
                  const curStat = actorStatKey[actor.id] || "atk";
                  const curStatVal = actorStatVal[actor.id] ?? "";
                  return (
                    <div key={actor.id} className="space-y-3 p-4">
                      <div className="flex flex-wrap items-center justify-between gap-2">
                        <div className="flex items-center gap-2">
                          <span className="text-sm font-semibold text-[var(--tc-text-primary)]">
                            {actor.name}
                          </span>
                          <span className="rounded border border-[var(--tc-border)] bg-[var(--tc-surface-3)] px-1.5 py-0.5 font-mono text-[10px]">
                            Lv.{actor.level}
                          </span>
                        </div>
                        <span className="font-mono text-[11px] text-[var(--tc-text-muted)]">
                          ATK {actor.atk} · DEF {actor.def}
                          {actor.mat !== undefined ? ` · MAT ${actor.mat}` : ""}
                          {actor.agi !== undefined ? ` · AGI ${actor.agi}` : ""}
                        </span>
                      </div>

                      <div className="space-y-1.5 font-mono text-[11px]">
                        <div>
                          <div className="mb-0.5 flex justify-between">
                            <span className="text-[var(--tc-text-muted)]">HP</span>
                            <span>
                              {actor.hp} / {actor.mhp}
                            </span>
                          </div>
                          <div className="h-1.5 overflow-hidden rounded-full bg-[var(--tc-surface-3)]">
                            <div
                              className="h-full bg-[var(--tc-success)]"
                              style={{ width: `${hpPct}%` }}
                            />
                          </div>
                        </div>
                        <div>
                          <div className="mb-0.5 flex justify-between">
                            <span className="text-[var(--tc-text-muted)]">MP</span>
                            <span>
                              {actor.mp} / {actor.mmp}
                            </span>
                          </div>
                          <div className="h-1.5 overflow-hidden rounded-full bg-[var(--tc-surface-3)]">
                            <div
                              className="h-full bg-[var(--tc-accent)]"
                              style={{ width: `${mpPct}%` }}
                            />
                          </div>
                        </div>
                      </div>

                      <div className="flex flex-wrap gap-1.5 pt-1">
                        <button
                          type="button"
                          onClick={() =>
                            onRunMod(
                              "mod.setActorStat",
                              { actorId: actor.id, stat: "level", value: actor.level + 10 },
                              `${actor.name} 等级 +10`
                            )
                          }
                          className="tc-btn-secondary px-2 py-1 text-[11px]"
                        >
                          等级 +10
                        </button>
                        <button
                          type="button"
                          onClick={() =>
                            onRunMod(
                              "mod.setActorStat",
                              { actorId: actor.id, stat: "exp", value: actor.exp + 50000 },
                              `${actor.name} 经验 +50000`
                            )
                          }
                          className="tc-btn-secondary px-2 py-1 text-[11px]"
                        >
                          EXP +50k
                        </button>
                        <button
                          type="button"
                          onClick={() =>
                            onRunMod(
                              "mod.setActorStat",
                              { actorId: actor.id, stat: "addAllParams", value: 100 },
                              `${actor.name} 全属性 +100`
                            )
                          }
                          className="tc-btn-secondary px-2 py-1 text-[11px]"
                        >
                          全属性 +100
                        </button>
                        <button
                          type="button"
                          onClick={() =>
                            onRunMod(
                              "mod.setActorStat",
                              { actorId: actor.id, stat: "hp", value: actor.mhp },
                              `${actor.name} HP 回满`
                            )
                          }
                          className="tc-btn-secondary px-2 py-1 text-[11px] text-[var(--tc-success)]"
                        >
                          回满 HP
                        </button>
                      </div>

                      <div className="flex items-center gap-1.5 pt-0.5 text-xs">
                        <select
                          value={curStat}
                          onChange={(e) =>
                            setActorStatKey((prev) => ({ ...prev, [actor.id]: e.target.value }))
                          }
                          className="tc-input w-24 px-2 py-1 text-[11px]"
                        >
                          <option value="level">等级 Lv</option>
                          <option value="mhp">最大 HP</option>
                          <option value="mmp">最大 MP</option>
                          <option value="atk">攻击 ATK</option>
                          <option value="def">防御 DEF</option>
                          <option value="mat">魔攻 MAT</option>
                          <option value="mdf">魔防 MDF</option>
                          <option value="agi">敏捷 AGI</option>
                          <option value="luk">幸运 LUK</option>
                        </select>
                        <input
                          type="number"
                          value={curStatVal}
                          onChange={(e) =>
                            setActorStatVal((prev) => ({ ...prev, [actor.id]: e.target.value }))
                          }
                          placeholder="目标值"
                          className="tc-input min-w-0 flex-1 px-2 py-1 font-mono text-[11px]"
                        />
                        <button
                          type="button"
                          disabled={!curStatVal.trim()}
                          onClick={() => {
                            const num = Number(curStatVal);
                            if (Number.isNaN(num)) return;
                            onRunMod(
                              "mod.setActorStat",
                              { actorId: actor.id, stat: curStat, value: num },
                              `${actor.name} ${curStat}=${num}`
                            );
                          }}
                          className="tc-btn-primary px-2.5 py-1 text-[11px]"
                        >
                          修改
                        </button>
                      </div>
                    </div>
                  );
                })}
              </div>
            )}
          </section>
        </div>
      )}

      {/* 2. 物品与金币 */}
      {subTab === "items" && (
        <div className="space-y-4">
          <section className="tc-card flex flex-wrap items-center justify-between gap-3 px-4 py-3">
            <div className="flex items-center gap-2.5">
              <span className="text-xs font-medium text-[var(--tc-text-secondary)]">
                持有金币 (Gold)
              </span>
              <input
                type="number"
                value={goldVal}
                onChange={(e) => setGoldVal(Number(e.target.value))}
                className="tc-input w-36 px-2.5 py-1 font-mono text-xs"
              />
              <button
                type="button"
                disabled={!connected}
                onClick={() => onRunMod("mod.setGold", { value: goldVal }, `设置金币=${goldVal}`)}
                className="tc-btn-primary px-3 py-1 text-xs"
              >
                应用
              </button>
            </div>
            <div className="flex gap-2">
              {[10000, 999999].map((preset) => (
                <button
                  key={preset}
                  type="button"
                  disabled={!connected}
                  onClick={() => {
                    setGoldVal(preset);
                    onRunMod("mod.setGold", { value: preset }, `设置金币=${preset}`);
                  }}
                  className="tc-btn-secondary px-2.5 py-1 font-mono text-[11px]"
                >
                  ={preset.toLocaleString()}
                </button>
              ))}
            </div>
          </section>

          <section className="tc-card overflow-hidden">
            <div className="flex flex-wrap items-center justify-between gap-2.5 border-b border-[var(--tc-border)] bg-[var(--tc-surface-3)]/50 px-4 py-2.5">
              <div className="flex overflow-hidden rounded-[5px] border border-[var(--tc-border)] text-[11px]">
                {(
                  [
                    ["all", "全部"],
                    ["item", "道具"],
                    ["weapon", "武器"],
                    ["armor", "防具"],
                  ] as const
                ).map(([k, lbl]) => (
                  <button
                    key={k}
                    type="button"
                    onClick={() => setItemCategory(k)}
                    className={`px-2.5 py-1 transition-colors duration-100 ${
                      itemCategory === k
                        ? "bg-[var(--tc-accent)] font-medium text-white"
                        : "bg-[var(--tc-surface-1)] text-[var(--tc-text-secondary)] hover:text-[var(--tc-text-primary)]"
                    }`}
                  >
                    {lbl}
                  </button>
                ))}
              </div>

              <div className="relative w-56">
                <Search className="pointer-events-none absolute top-1/2 left-2.5 h-3.5 w-3.5 -translate-y-1/2 text-[var(--tc-text-muted)]" />
                <input
                  value={itemQuery}
                  onChange={(e) => setItemQuery(e.target.value)}
                  placeholder="检索 ID 或物品名称..."
                  className="tc-input w-full py-1 pr-2.5 pl-8 text-xs"
                />
              </div>
            </div>

            {filteredItems.length === 0 ? (
              <div className="py-10 text-center text-xs text-[var(--tc-text-muted)]">
                暂无匹配的物品数据，请先同步实时快照。
              </div>
            ) : (
              <div className="max-h-[420px] divide-y divide-[var(--tc-border)] overflow-y-auto">
                {filteredItems.slice(0, 120).map((it) => {
                  const cmd =
                    it.kind === "weapon"
                      ? "mod.setWeapon"
                      : it.kind === "armor"
                      ? "mod.setArmor"
                      : "mod.setItem";
                  return (
                    <div
                      key={`${it.kind}-${it.id}`}
                      className="flex items-center justify-between px-4 py-2 text-xs hover:bg-[var(--tc-surface-hover)]"
                    >
                      <div className="flex min-w-0 items-center gap-2.5">
                        <span className="w-10 font-mono text-[11px] text-[var(--tc-text-muted)]">
                          #{it.id}
                        </span>
                        <span className="truncate font-medium text-[var(--tc-text-primary)]">
                          {it.name}
                        </span>
                        <span className="font-mono text-[11px] text-[var(--tc-text-secondary)]">
                          ×{it.count}
                        </span>
                      </div>
                      <div className="flex shrink-0 gap-1.5">
                        <button
                          type="button"
                          onClick={() =>
                            onRunMod(cmd, { itemId: it.id, count: it.count + 1 }, `${it.name} +1`)
                          }
                          className="tc-btn-secondary px-2 py-0.5 font-mono text-[11px]"
                        >
                          +1
                        </button>
                        <button
                          type="button"
                          onClick={() =>
                            onRunMod(cmd, { itemId: it.id, count: it.count + 10 }, `${it.name} +10`)
                          }
                          className="tc-btn-secondary px-2 py-0.5 font-mono text-[11px]"
                        >
                          +10
                        </button>
                        <button
                          type="button"
                          onClick={() =>
                            onRunMod(cmd, { itemId: it.id, count: 99 }, `${it.name} = 99`)
                          }
                          className="tc-btn-primary px-2 py-0.5 font-mono text-[11px]"
                        >
                          =99
                        </button>
                        {it.count > 0 && (
                          <button
                            type="button"
                            onClick={() =>
                              onRunMod(cmd, { itemId: it.id, count: 0 }, `${it.name} 清零`)
                            }
                            className="tc-btn-secondary px-1.5 py-0.5 text-[11px] text-[var(--tc-text-muted)]"
                          >
                            0
                          </button>
                        )}
                      </div>
                    </div>
                  );
                })}
              </div>
            )}
          </section>
        </div>
      )}

      {/* 3. 开关与变量 */}
      {subTab === "switches" && (
        <div className="grid grid-cols-1 gap-4 xl:grid-cols-2">
          <section className="tc-card overflow-hidden">
            <div className="flex items-center justify-between border-b border-[var(--tc-border)] bg-[var(--tc-surface-3)]/50 px-4 py-2.5">
              <span className="text-xs font-semibold text-[var(--tc-text-primary)]">
                全局开关 (Switches)
              </span>
              <input
                value={swQuery}
                onChange={(e) => setSwQuery(e.target.value)}
                placeholder="筛选 ID / 名称"
                className="tc-input w-40 px-2.5 py-1 text-xs"
              />
            </div>

            <div className="space-y-2.5 p-4">
              <div className="flex items-center gap-2 text-xs">
                <span className="text-[var(--tc-text-muted)]">直写 #</span>
                <input
                  type="number"
                  value={manualSwId}
                  onChange={(e) => setManualSwId(Number(e.target.value))}
                  className="tc-input w-20 px-2 py-1 font-mono"
                />
                <select
                  value={manualSwVal ? "1" : "0"}
                  onChange={(e) => setManualSwVal(e.target.value === "1")}
                  className="tc-input flex-1 px-2 py-1"
                >
                  <option value="1">ON</option>
                  <option value="0">OFF</option>
                </select>
                <button
                  type="button"
                  onClick={() =>
                    onRunMod(
                      "mod.setSwitch",
                      { id: manualSwId, value: manualSwVal },
                      `开关 #${manualSwId}=${manualSwVal}`
                    )
                  }
                  className="tc-btn-primary px-3 py-1 text-xs"
                >
                  应用
                </button>
              </div>

              <div className="tc-card-inset flex flex-wrap items-center justify-between gap-2 px-3 py-2 text-xs">
                <span className="text-[var(--tc-text-secondary)]">当前地图独立开关</span>
                <div className="flex items-center gap-1.5">
                  {(["A", "B", "C", "D"] as const).map((l) => (
                    <button
                      key={l}
                      type="button"
                      onClick={() => setSelfLetter(l)}
                      className={`rounded border px-2 py-0.5 font-mono text-[11px] ${
                        selfLetter === l
                          ? "border-[var(--tc-brand)] bg-[var(--tc-brand-soft)] font-semibold text-[var(--tc-brand)]"
                          : "border-[var(--tc-border)] bg-[var(--tc-surface-1)] text-[var(--tc-text-secondary)]"
                      }`}
                    >
                      {l}
                    </button>
                  ))}
                  <button
                    type="button"
                    onClick={() =>
                      onRunMod(
                        "mod.toggleAllSelfSwitch",
                        { letter: selfLetter, value: true },
                        `当前地图独立开关 ${selfLetter} 全部 ON`
                      )
                    }
                    className="tc-btn-secondary px-2 py-0.5 text-[11px] text-[var(--tc-success)]"
                  >
                    全 ON
                  </button>
                  <button
                    type="button"
                    onClick={() =>
                      onRunMod(
                        "mod.toggleAllSelfSwitch",
                        { letter: selfLetter, value: false },
                        `当前地图独立开关 ${selfLetter} 全部 OFF`
                      )
                    }
                    className="tc-btn-secondary px-2 py-0.5 text-[11px]"
                  >
                    全 OFF
                  </button>
                </div>
              </div>

              <div className="max-h-72 divide-y divide-[var(--tc-border)] overflow-y-auto rounded-[5px] border border-[var(--tc-border)]">
                {filteredSwitches.length === 0 ? (
                  <div className="py-8 text-center text-xs text-[var(--tc-text-muted)]">
                    未加载快照，可使用上方直写框或同步实时快照。
                  </div>
                ) : (
                  filteredSwitches.slice(0, 120).map((sw) => (
                    <div key={sw.id} className="flex items-center justify-between px-3 py-1.5 text-xs">
                      <span className="truncate text-[var(--tc-text-primary)]">
                        <span className="mr-2 font-mono text-[var(--tc-text-muted)]">#{sw.id}</span>
                        {sw.name || "(未命名开关)"}
                      </span>
                      <button
                        type="button"
                        onClick={() =>
                          onRunMod(
                            "mod.setSwitch",
                            { id: sw.id, value: !sw.value },
                            `开关 #${sw.id} -> ${!sw.value}`
                          )
                        }
                        className={`rounded border px-2 py-0.5 font-mono text-[10px] font-medium ${
                          sw.value
                            ? "border-[var(--tc-success)]/40 bg-[var(--tc-success-soft)] text-[var(--tc-success)]"
                            : "border-[var(--tc-border)] bg-[var(--tc-surface-3)] text-[var(--tc-text-muted)]"
                        }`}
                      >
                        {sw.value ? "ON" : "OFF"}
                      </button>
                    </div>
                  ))
                )}
              </div>
            </div>
          </section>

          <section className="tc-card overflow-hidden">
            <div className="flex items-center justify-between border-b border-[var(--tc-border)] bg-[var(--tc-surface-3)]/50 px-4 py-2.5">
              <span className="text-xs font-semibold text-[var(--tc-text-primary)]">
                游戏变量 (Variables)
              </span>
              <input
                value={varQuery}
                onChange={(e) => setVarQuery(e.target.value)}
                placeholder="筛选 ID / 名称"
                className="tc-input w-40 px-2.5 py-1 text-xs"
              />
            </div>

            <div className="space-y-2.5 p-4">
              <div className="flex items-center gap-2 text-xs">
                <span className="text-[var(--tc-text-muted)]">直写 #</span>
                <input
                  type="number"
                  value={manualVarId}
                  onChange={(e) => setManualVarId(Number(e.target.value))}
                  className="tc-input w-20 px-2 py-1 font-mono"
                />
                <input
                  type="number"
                  value={manualVarVal}
                  onChange={(e) => setManualVarVal(Number(e.target.value))}
                  className="tc-input min-w-0 flex-1 px-2 py-1 font-mono"
                />
                <button
                  type="button"
                  onClick={() =>
                    onRunMod(
                      "mod.setVariable",
                      { id: manualVarId, value: manualVarVal },
                      `变量 #${manualVarId}=${manualVarVal}`
                    )
                  }
                  className="tc-btn-primary px-3 py-1 text-xs"
                >
                  应用
                </button>
              </div>

              <div className="max-h-84 divide-y divide-[var(--tc-border)] overflow-y-auto rounded-[5px] border border-[var(--tc-border)]">
                {filteredVars.length === 0 ? (
                  <div className="py-8 text-center text-xs text-[var(--tc-text-muted)]">
                    未加载快照，可使用上方直写框或同步实时快照。
                  </div>
                ) : (
                  filteredVars.slice(0, 120).map((vr) => {
                    const draft = varDrafts[vr.id] ?? String(vr.value);
                    const applyVar = () => {
                      const num = Number(draft);
                      if (Number.isNaN(num)) return;
                      onRunMod(
                        "mod.setVariable",
                        { id: vr.id, value: num },
                        `变量 #${vr.id}=${num}`
                      );
                    };
                    return (
                      <div key={vr.id} className="flex items-center justify-between gap-2 px-3 py-1.5 text-xs">
                        <span className="min-w-0 flex-1 truncate text-[var(--tc-text-primary)]">
                          <span className="mr-2 font-mono text-[var(--tc-text-muted)]">#{vr.id}</span>
                          {vr.name || "(未命名变量)"}
                        </span>
                        <div className="flex shrink-0 items-center gap-1.5">
                          <input
                            type="number"
                            value={draft}
                            onChange={(e) =>
                              setVarDrafts((prev) => ({ ...prev, [vr.id]: e.target.value }))
                            }
                            onKeyDown={(e) => {
                              if (e.key === "Enter") applyVar();
                            }}
                            className="tc-input w-20 px-2 py-0.5 font-mono text-[11px]"
                          />
                          <button
                            type="button"
                            onClick={applyVar}
                            className="tc-btn-secondary px-2 py-0.5 text-[11px]"
                          >
                            写入
                          </button>
                        </div>
                      </div>
                    );
                  })
                )}
              </div>
            </div>
          </section>
        </div>
      )}

      {/* 4. 探索与倍速 */}
      {subTab === "explore" && (
        <div className="space-y-4">
          <div className="grid grid-cols-1 gap-4 md:grid-cols-2">
            <ToggleCard
              title="穿墙模式（Through）"
              desc="无视地图碰撞与障碍物（切图保持生效）"
              active={through}
              disabled={!connected}
              onClick={() => {
                const next = !through;
                setThrough(next);
                onRunMod("mod.setThrough", { enabled: next }, `穿墙模式 ${next ? "开启" : "关闭"}`);
              }}
            />
            <ToggleCard
              title="地图免遇敌"
              desc="屏蔽随机踩雷遇敌触发"
              active={noEncounter}
              disabled={!connected}
              onClick={() => {
                const next = !noEncounter;
                setNoEncounter(next);
                onRunMod("mod.setNoEncounter", { enabled: next }, `免遇敌 ${next ? "开启" : "关闭"}`);
              }}
            />

            <section className="tc-card space-y-3 p-4">
              <div className="flex items-center justify-between text-xs">
                <span className="font-semibold text-[var(--tc-text-primary)]">全局游戏倍速</span>
                <span className="font-mono font-medium text-[var(--tc-brand)]">{speedVal}x</span>
              </div>
              <div className="flex flex-wrap gap-2">
                {[1, 1.5, 2, 3, 5].map((v) => (
                  <button
                    key={v}
                    type="button"
                    disabled={!connected}
                    onClick={() => {
                      setSpeedVal(v);
                      onRunMod("mod.setSpeed", { multiplier: v }, `全局倍速 ${v}x`);
                    }}
                    className={`px-3 py-1 font-mono text-xs ${
                      speedVal === v ? "tc-btn-primary" : "tc-btn-secondary"
                    }`}
                  >
                    {v}x
                  </button>
                ))}
              </div>
            </section>

            <section className="tc-card space-y-3 p-4">
              <div className="flex items-center justify-between text-xs">
                <span className="font-semibold text-[var(--tc-text-primary)]">角色移动速度</span>
                <span className="font-mono font-medium text-[var(--tc-brand)]">{moveSpeed}</span>
              </div>
              <div className="flex flex-wrap gap-2">
                {[3, 4, 5, 6, 7].map((v) => (
                  <button
                    key={v}
                    type="button"
                    disabled={!connected}
                    onClick={() => {
                      setMoveSpeed(v);
                      onRunMod("mod.setMoveSpeed", { speed: v }, `移动速度设为 ${v}`);
                    }}
                    className={`px-3 py-1 font-mono text-xs ${
                      moveSpeed === v ? "tc-btn-primary" : "tc-btn-secondary"
                    }`}
                  >
                    {v}
                  </button>
                ))}
              </div>
            </section>
          </div>

          <section className="tc-card overflow-hidden">
            <div className="flex flex-wrap items-center justify-between gap-2 border-b border-[var(--tc-border)] bg-[var(--tc-surface-3)]/50 px-4 py-2.5 text-xs">
              <div className="flex items-center gap-2">
                <Compass className="h-3.5 w-3.5 text-[var(--tc-brand)]" />
                <span className="font-semibold text-[var(--tc-text-primary)]">地图传送 (Teleport)</span>
                {snapshot?.currentMap && (
                  <span className="font-mono text-[11px] text-[var(--tc-text-muted)]">
                    当前：#{snapshot.currentMap.id} {snapshot.currentMap.name} ({snapshot.currentMap.x}, {snapshot.currentMap.y})
                  </span>
                )}
              </div>
              <button
                type="button"
                disabled={!connected}
                onClick={() => onRunMod("mod.openSave", {}, "强制呼出存档界面")}
                className="tc-btn-secondary inline-flex items-center gap-1.5 px-2.5 py-1 text-[11px]"
              >
                <Save className="h-3 w-3" />
                任意位置强制存档
              </button>
            </div>

            <div className="space-y-3 p-4 text-xs">
              <div className="flex flex-wrap items-center gap-2">
                <input
                  value={mapQuery}
                  onChange={(e) => setMapQuery(e.target.value)}
                  placeholder="搜索地图 ID 或名称..."
                  className="tc-input w-44 px-2.5 py-1.5 text-xs"
                />
                <select
                  value={teleportMapId}
                  onChange={(e) => setTeleportMapId(Number(e.target.value))}
                  className="tc-input min-w-[200px] flex-1 px-2.5 py-1.5 font-mono text-xs"
                >
                  {filteredMaps.length === 0 ? (
                    <option value={teleportMapId}>
                      地图 #{teleportMapId}（同步快照加载完整地图表）
                    </option>
                  ) : (
                    filteredMaps.map((m) => (
                      <option key={m.id} value={m.id}>
                        #{m.id} {m.name || "(未命名地图)"}
                      </option>
                    ))
                  )}
                </select>
                <span className="text-[var(--tc-text-muted)]">X</span>
                <input
                  type="number"
                  value={teleportX}
                  onChange={(e) => setTeleportX(Number(e.target.value))}
                  className="tc-input w-16 px-2 py-1.5 font-mono text-xs"
                />
                <span className="text-[var(--tc-text-muted)]">Y</span>
                <input
                  type="number"
                  value={teleportY}
                  onChange={(e) => setTeleportY(Number(e.target.value))}
                  className="tc-input w-16 px-2 py-1.5 font-mono text-xs"
                />
                <button
                  type="button"
                  disabled={!connected || teleportMapId <= 0}
                  onClick={() =>
                    onRunMod(
                      "mod.teleport",
                      { mapId: teleportMapId, x: teleportX, y: teleportY },
                      `传送至地图 #${teleportMapId} (${teleportX}, ${teleportY})`
                    )
                  }
                  className="tc-btn-primary px-3 py-1.5 text-xs"
                >
                  立即传送
                </button>
              </div>
              <p className="text-[11px] text-[var(--tc-text-muted)]">
                提示：传送前建议先在上方点击「任意位置强制存档」保留备份；若传送到障碍物上可配合开启「穿墙模式」脱困。
              </p>
            </div>
          </section>
        </div>
      )}

      {/* 5. 内存扫描 & Cheat Table */}
      {subTab === "memscan" && (
        <div className="space-y-4">
          <section className="tc-card flex flex-wrap items-center gap-3 px-4 py-3 text-xs">
            <span className="font-medium text-[var(--tc-text-secondary)]">外部 Cheat Engine</span>
            <input
              value={cePath}
              onChange={(e) => setCePath(e.target.value)}
              placeholder="Cheat Engine.exe 路径..."
              className="tc-input min-w-0 flex-1 px-2.5 py-1.5 font-mono"
            />
            <button
              type="button"
              onClick={async () => {
                try {
                  await launchExternalCe(cePath);
                  onToast?.("success", "已启动外部 Cheat Engine");
                } catch (err) {
                  onToast?.("error", String(err));
                }
              }}
              className="tc-btn-secondary inline-flex items-center gap-1.5 px-3 py-1.5"
            >
              <ExternalLink className="h-3.5 w-3.5" />
              启动 CE
            </button>
          </section>

          <div className="grid grid-cols-1 gap-4 xl:grid-cols-12">
            <section className="tc-card overflow-hidden text-xs xl:col-span-7">
              <div className="flex items-center justify-between border-b border-[var(--tc-border)] bg-[var(--tc-surface-3)]/50 px-4 py-2.5">
                <span className="font-semibold text-[var(--tc-text-primary)]">进程内存扫描器</span>
                <button
                  type="button"
                  onClick={async () => {
                    const list = await listProcesses();
                    setMemProcesses(list);
                    if (list.length > 0 && memPid === 0) setMemPid(list[0].pid);
                  }}
                  className="tc-btn-secondary inline-flex items-center gap-1 px-2.5 py-1 text-[11px]"
                >
                  <RefreshCw className="h-3 w-3" />
                  刷新进程
                </button>
              </div>

              <div className="space-y-3 p-4">
                <div className="grid grid-cols-1 gap-2 sm:grid-cols-12">
                  <select
                    value={memPid}
                    onChange={(e) => setMemPid(Number(e.target.value))}
                    className="tc-input px-2.5 py-1.5 font-mono sm:col-span-5"
                  >
                    <option value={0}>选择目标进程 ({memProcesses.length})</option>
                    {trackedPid && !memProcesses.some((p) => p.pid === trackedPid) && (
                      <option value={trackedPid}>[{trackedPid}] 当前已启动游戏</option>
                    )}
                    {memProcesses.map((p) => (
                      <option key={p.pid} value={p.pid}>
                        [{p.pid}] {p.name}
                      </option>
                    ))}
                  </select>
                  <select
                    value={memType}
                    onChange={(e) => setMemType(e.target.value as MemValueType)}
                    className="tc-input px-2 py-1.5 font-mono sm:col-span-3"
                  >
                    <option value="i32">4 Bytes (i32)</option>
                    <option value="i64">8 Bytes (i64)</option>
                    <option value="f32">Float (f32)</option>
                    <option value="f64">Double (f64)</option>
                  </select>
                  <input
                    value={memVal}
                    onChange={(e) => setMemVal(e.target.value)}
                    placeholder="数值"
                    className="tc-input px-2.5 py-1.5 font-mono sm:col-span-2"
                  />
                  <button
                    type="button"
                    disabled={memPid === 0}
                    onClick={async () => {
                      try {
                        const res = await memScanFirst(memPid, memType, memVal);
                        setMemResult(res);
                        onToast?.("info", `首次扫描命中 ${res.totalCount} 个地址`);
                      } catch (err) {
                        onToast?.("error", String(err));
                      }
                    }}
                    className="tc-btn-primary px-2.5 py-1.5 sm:col-span-2"
                  >
                    首次扫描
                  </button>
                </div>

                <div className="flex flex-wrap gap-2">
                  <button
                    type="button"
                    disabled={!memResult}
                    onClick={async () => {
                      try {
                        const res = await memScanNext("exact", memVal);
                        setMemResult(res);
                      } catch (err) {
                        onToast?.("error", String(err));
                      }
                    }}
                    className="tc-btn-secondary px-2.5 py-1 text-[11px]"
                  >
                    再次扫描 (精确)
                  </button>
                  <button
                    type="button"
                    disabled={!memResult}
                    onClick={async () => {
                      try {
                        const res = await memScanNext("increased", memVal);
                        setMemResult(res);
                      } catch (err) {
                        onToast?.("error", String(err));
                      }
                    }}
                    className="tc-btn-secondary px-2.5 py-1 text-[11px] text-[var(--tc-success)]"
                  >
                    数值变大
                  </button>
                  <button
                    type="button"
                    disabled={!memResult}
                    onClick={async () => {
                      try {
                        const res = await memScanNext("decreased", memVal);
                        setMemResult(res);
                      } catch (err) {
                        onToast?.("error", String(err));
                      }
                    }}
                    className="tc-btn-secondary px-2.5 py-1 text-[11px] text-[var(--tc-warn)]"
                  >
                    数值变小
                  </button>
                  {memResult && (
                    <span className="ml-auto self-center font-mono text-[11px] text-[var(--tc-text-muted)]">
                      命中 {memResult.totalCount} 项
                    </span>
                  )}
                </div>

                <div className="max-h-72 divide-y divide-[var(--tc-border)] overflow-y-auto rounded-[5px] border border-[var(--tc-border)]">
                  {!memResult || memResult.preview.length === 0 ? (
                    <div className="py-10 text-center text-xs text-[var(--tc-text-muted)]">
                      选择进程并输入目标数值开始首次扫描
                    </div>
                  ) : (
                    memResult.preview.map((m) => {
                      const draft = writeEdits[m.address] ?? m.value;
                      return (
                        <div key={m.address} className="flex items-center justify-between gap-2 px-3 py-1.5">
                          <span className="font-mono text-[11px] text-[var(--tc-accent-fg)]">
                            {m.address}
                          </span>
                          <div className="flex items-center gap-1.5">
                            <input
                              value={draft}
                              onChange={(e) =>
                                setWriteEdits((prev) => ({ ...prev, [m.address]: e.target.value }))
                              }
                              className="tc-input w-24 px-2 py-0.5 font-mono text-[11px]"
                            />
                            <button
                              type="button"
                              onClick={async () => {
                                try {
                                  await memWriteValue(m.address, draft);
                                  onToast?.("success", `已写入 ${m.address} = ${draft}`);
                                } catch (err) {
                                  onToast?.("error", String(err));
                                }
                              }}
                              className="tc-btn-primary px-2 py-0.5 text-[11px]"
                            >
                              改写
                            </button>
                            <button
                              type="button"
                              title="固定到常用地址表"
                              onClick={() =>
                                setPinnedAddrs((prev) =>
                                  prev.some((p) => p.address === m.address)
                                    ? prev
                                    : [
                                        ...prev,
                                        {
                                          address: m.address,
                                          label: `地址 ${prev.length + 1}`,
                                          type: memType,
                                          value: draft,
                                        },
                                      ]
                                )
                              }
                              className="tc-btn-secondary p-1"
                            >
                              <BookmarkPlus className="h-3.5 w-3.5" />
                            </button>
                          </div>
                        </div>
                      );
                    })
                  )}
                </div>
              </div>
            </section>

            <section className="tc-card overflow-hidden text-xs xl:col-span-5">
              <div className="flex items-center justify-between border-b border-[var(--tc-border)] bg-[var(--tc-surface-3)]/50 px-4 py-2.5">
                <span className="font-semibold text-[var(--tc-text-primary)]">
                  常用地址表 (Cheat Table)
                </span>
                <span className="font-mono text-[11px] text-[var(--tc-text-muted)]">
                  {pinnedAddrs.length} 项
                </span>
              </div>

              <div className="p-4">
                {pinnedAddrs.length === 0 ? (
                  <div className="py-14 text-center text-[11px] text-[var(--tc-text-muted)]">
                    点击左侧扫描结果中的收藏图标，可将关键内存地址固定于此。
                  </div>
                ) : (
                  <div className="space-y-2">
                    {pinnedAddrs.map((item, idx) => (
                      <div key={item.address} className="tc-card-inset space-y-2 p-3">
                        <div className="flex items-center justify-between gap-2">
                          <input
                            value={item.label}
                            onChange={(e) =>
                              setPinnedAddrs((prev) =>
                                prev.map((x, i) => (i === idx ? { ...x, label: e.target.value } : x))
                              )
                            }
                            className="tc-input flex-1 px-2 py-1 text-xs font-medium"
                          />
                          <button
                            type="button"
                            onClick={() =>
                              setPinnedAddrs((prev) => prev.filter((_, i) => i !== idx))
                            }
                            className="rounded p-1 text-[var(--tc-text-muted)] hover:bg-[var(--tc-danger-soft)] hover:text-[var(--tc-danger)]"
                          >
                            <Trash2 className="h-3.5 w-3.5" />
                          </button>
                        </div>
                        <div className="flex items-center gap-2">
                          <span className="font-mono text-[10px] text-[var(--tc-accent-fg)]">
                            {item.address} ({item.type})
                          </span>
                          <input
                            value={item.value}
                            onChange={(e) =>
                              setPinnedAddrs((prev) =>
                                prev.map((x, i) => (i === idx ? { ...x, value: e.target.value } : x))
                              )
                            }
                            className="tc-input ml-auto w-24 px-2 py-0.5 font-mono text-[11px]"
                          />
                          <button
                            type="button"
                            disabled={memPid === 0}
                            onClick={async () => {
                              try {
                                await memWriteValue(item.address, item.value);
                                onToast?.("success", `已写入 ${item.label} = ${item.value}`);
                              } catch (err) {
                                onToast?.("error", String(err));
                              }
                            }}
                            className="tc-btn-primary px-2.5 py-0.5 text-[11px]"
                          >
                            写入
                          </button>
                        </div>
                      </div>
                    ))}
                  </div>
                )}
              </div>
            </section>
          </div>
        </div>
      )}
    </div>
  );
};

function ToggleCard({
  title,
  desc,
  active,
  disabled,
  onClick,
}: {
  title: string;
  desc: string;
  active: boolean;
  disabled: boolean;
  onClick: () => void;
}) {
  return (
    <button
      type="button"
      disabled={disabled}
      onClick={onClick}
      className="tc-card flex items-center justify-between p-4 text-left transition-colors duration-100 hover:border-[var(--tc-border-strong)] disabled:opacity-45"
    >
      <div>
        <div className="text-xs font-semibold text-[var(--tc-text-primary)]">{title}</div>
        <div className="mt-0.5 text-[11px] text-[var(--tc-text-muted)]">{desc}</div>
      </div>
      <span
        className={`relative inline-flex h-5 w-9 shrink-0 items-center rounded-full border transition-colors duration-150 ${
          active
            ? "border-[var(--tc-accent)] bg-[var(--tc-accent)]"
            : "border-[var(--tc-border-strong)] bg-[var(--tc-surface-3)]"
        }`}
      >
        <span
          className={`inline-block h-3.5 w-3.5 rounded-full bg-white transition-transform duration-150 ${
            active ? "translate-x-4" : "translate-x-0.5"
          }`}
        />
      </span>
    </button>
  );
}
