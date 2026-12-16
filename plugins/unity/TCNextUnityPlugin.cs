// Trans Console (TC-Next) Unity (BepInEx + Harmony) 轻量插件
// 支持 UGUI Text 与 TextMeshPro (TMP_Text) 实时拦截、WebSocket RPC 通信与 Time.timeScale 倍速
using BepInEx;
using HarmonyLib;
using System;
using System.Collections.Concurrent;
using System.Collections.Generic;
using System.IO;
using System.Net.WebSockets;
using System.Text;
using System.Text.RegularExpressions;
using System.Threading;
using System.Threading.Tasks;
using UnityEngine;

namespace TCNext.UnityBridge
{
    [BepInPlugin("app.transconsole.tcnext.unity", "Trans Console (TC-Next) Unity Bridge", "0.1.0")]
    public class TCNextUnityPlugin : BaseUnityPlugin
    {
        public static readonly ConcurrentDictionary<string, string> Cache = new ConcurrentDictionary<string, string>();
        private static readonly ConcurrentQueue<string> PendingQueue = new ConcurrentQueue<string>();
        private static readonly ConcurrentDictionary<string, byte> PendingSet = new ConcurrentDictionary<string, byte>();
        private static readonly ConcurrentQueue<Action> MainThreadActions = new ConcurrentQueue<Action>();
        private static readonly List<(WeakReference Target, string Original)> TrackedComponents = new List<(WeakReference, string)>();
        private static readonly object TrackLock = new object();
        private static float _timeScale = 1.0f;
        private static int _wsPort = 0;
        private static string _authToken = "";
        private static string _gameId = "unity_default";
        private static CancellationTokenSource _cts = new CancellationTokenSource();

        private void Awake()
        {
            LoadBridgeConfig();
            var harmony = new Harmony("app.transconsole.tcnext.unity");
            harmony.PatchAll();
            TryPatchTextType(harmony, "UnityEngine.UI.Text");
            TryPatchTextType(harmony, "TMPro.TMP_Text");

            if (_wsPort > 0 && !string.IsNullOrEmpty(_authToken))
            {
                Task.Run(() => WsLoopAsync(_cts.Token));
            }
            Logger.LogInfo($"Trans Console (TC-Next) Unity Bridge initialized (WS:{_wsPort}).");
        }

        private void OnDestroy()
        {
            _cts.Cancel();
        }

        private void Update()
        {
            if (Math.Abs(Time.timeScale - _timeScale) > 0.01f)
            {
                Time.timeScale = _timeScale;
            }
            while (MainThreadActions.TryDequeue(out var act))
            {
                try { act(); } catch { }
            }
        }

        public static void TrackComponent(object instance, string original)
        {
            if (instance == null || string.IsNullOrEmpty(original)) return;
            lock (TrackLock)
            {
                if (TrackedComponents.Count > 500)
                {
                    TrackedComponents.RemoveAll(x => !x.Target.IsAlive);
                }
                TrackedComponents.Add((new WeakReference(instance), original));
            }
        }

        private static void RefreshTrackedTexts()
        {
            MainThreadActions.Enqueue(() =>
            {
                lock (TrackLock)
                {
                    for (int i = TrackedComponents.Count - 1; i >= 0; i--)
                    {
                        var item = TrackedComponents[i];
                        var obj = item.Target.Target;
                        if (obj == null)
                        {
                            TrackedComponents.RemoveAt(i);
                            continue;
                        }
                        if (Cache.TryGetValue(item.Original, out var translated))
                        {
                            try
                            {
                                var prop = AccessTools.Property(obj.GetType(), "text");
                                prop?.SetValue(obj, translated, null);
                            }
                            catch { }
                        }
                    }
                }
            });
        }

        private void LoadBridgeConfig()
        {
            try
            {
                var cfgPath = Path.Combine(Paths.PluginPath, "tc_next_bridge.json");
                if (!File.Exists(cfgPath)) return;
                var json = File.ReadAllText(cfgPath, Encoding.UTF8);
                var mPort = Regex.Match(json, "\"wsPort\"\\s*:\\s*(\\d+)");
                var mTok = Regex.Match(json, "\"authToken\"\\s*:\\s*\"([^\"]+)\"");
                var mGid = Regex.Match(json, "\"gameId\"\\s*:\\s*\"([^\"]+)\"");
                if (mPort.Success) int.TryParse(mPort.Groups[1].Value, out _wsPort);
                if (mTok.Success) _authToken = mTok.Groups[1].Value;
                if (mGid.Success) _gameId = mGid.Groups[1].Value;
            }
            catch (Exception ex)
            {
                Logger.LogWarning($"Failed to read tc_next_bridge.json: {ex.Message}");
            }
        }

        private void TryPatchTextType(Harmony harmony, string typeName)
        {
            try
            {
                var t = AccessTools.TypeByName(typeName);
                if (t == null) return;
                var prop = AccessTools.PropertySetter(t, "text");
                if (prop != null)
                {
                    var prefix = new HarmonyMethod(typeof(UguiTextPatch), nameof(UguiTextPatch.Prefix));
                    harmony.Patch(prop, prefix: prefix);
                }
                var setText1 = AccessTools.Method(t, "SetText", new[] { typeof(string) });
                if (setText1 != null)
                {
                    harmony.Patch(setText1, prefix: new HarmonyMethod(typeof(TmpSetTextPatch), nameof(TmpSetTextPatch.Prefix)));
                }
                var setText2 = AccessTools.Method(t, "SetText", new[] { typeof(string), typeof(bool) });
                if (setText2 != null)
                {
                    harmony.Patch(setText2, prefix: new HarmonyMethod(typeof(TmpSetTextPatch), nameof(TmpSetTextPatch.Prefix)));
                }
            }
            catch { }
        }

        public static string TranslateIfCached(string original)
        {
            if (string.IsNullOrWhiteSpace(original)) return original;
            if (Regex.IsMatch(original.Trim(), @"^[\d\s.,:/+\-%()]+$")) return original;
            if (Cache.TryGetValue(original, out var translated)) return translated;
            if (PendingSet.TryAdd(original, 1))
            {
                PendingQueue.Enqueue(original);
            }
            return original;
        }

        private static bool _sidecarSpawned = false;

        private static bool TrySpawnLocalSidecar()
        {
            if (_sidecarSpawned) return false;
            try
            {
                var subDir = Path.Combine(Paths.GameRootPath, ".tcnext");
                var exePath = Path.Combine(subDir, "tc-next.exe");
                if (File.Exists(exePath))
                {
                    _sidecarSpawned = true;
                    var psi = new System.Diagnostics.ProcessStartInfo
                    {
                        FileName = exePath,
                        Arguments = $"--port 28766 --parent-pid {System.Diagnostics.Process.GetCurrentProcess().Id} --minimized",
                        WorkingDirectory = subDir,
                        UseShellExecute = true
                    };
                    System.Diagnostics.Process.Start(psi);
                    return true;
                }
            }
            catch { }
            return false;
        }

        private static async Task WsLoopAsync(CancellationToken ct)
        {
            int targetPort = _wsPort;
            int sidecarPort = (_wsPort == 28766) ? 28765 : 28766;
            int sidecarBootRetries = 0;
            while (!ct.IsCancellationRequested)
            {
                using (var ws = new ClientWebSocket())
                {
                    try
                    {
                        await ws.ConnectAsync(new Uri($"ws://127.0.0.1:{targetPort}"), ct);
                        sidecarBootRetries = 0;
                        var hello = $"{{\"id\":\"0\",\"method\":\"hello\",\"params\":{{\"authToken\":\"{EscapeJson(_authToken)}\",\"engine\":\"unity\",\"gameName\":\"{EscapeJson(Application.productName)}\",\"gameId\":\"{EscapeJson(_gameId)}\"}}}}";
                        await SendTextAsync(ws, hello, ct);
                        await ReceiveTextAsync(ws, ct);

                        int seq = 1;
                        var pendingBatches = new ConcurrentDictionary<string, List<string>>();
                        var recvTask = Task.Run(async () =>
                        {
                            while (ws.State == WebSocketState.Open && !ct.IsCancellationRequested)
                            {
                                var msg = await ReceiveTextAsync(ws, ct);
                                if (string.IsNullOrEmpty(msg)) continue;
                                var idMatch = Regex.Match(msg, "\"id\"\\s*:\\s*\"([^\"]+)\"");
                                if (idMatch.Success && pendingBatches.TryRemove(idMatch.Groups[1].Value, out var reqBatch))
                                {
                                    ParseTranslations(reqBatch, msg);
                                }
                                else if (msg.Contains("\"mod.setSpeed\""))
                                {
                                    var sp = Regex.Match(msg, "\"multiplier\"\\s*:\\s*([\\d.]+)");
                                    if (sp.Success && float.TryParse(sp.Groups[1].Value, out var val))
                                    {
                                        _timeScale = Math.Max(0.5f, Math.Min(8.0f, val));
                                    }
                                }
                                else if (msg.Contains("\"text.bulkCache\""))
                                {
                                    ParseBulkDict(msg);
                                }
                                else if (msg.Contains("\"text.patchSingle\""))
                                {
                                    var sm = Regex.Match(msg, "\"source\"\\s*:\\s*\"((?:\\\\.|[^\"])*)\"");
                                    var tm = Regex.Match(msg, "\"translated\"\\s*:\\s*\"((?:\\\\.|[^\"])*)\"");
                                    if (sm.Success && tm.Success)
                                    {
                                        Cache[Regex.Unescape(sm.Groups[1].Value)] = Regex.Unescape(tm.Groups[1].Value);
                                    }
                                }
                            }
                        }, ct);

                        while (ws.State == WebSocketState.Open && !ct.IsCancellationRequested && !recvTask.IsFaulted)
                        {
                            var batch = new List<string>();
                            while (batch.Count < 16 && PendingQueue.TryDequeue(out var item))
                            {
                                PendingSet.TryRemove(item, out _);
                                batch.Add(item);
                            }

                            if (batch.Count > 0)
                            {
                                var reqId = (seq++).ToString();
                                pendingBatches[reqId] = batch;
                                var sb = new StringBuilder();
                                sb.Append($"{{\"id\":\"{reqId}\",\"method\":\"text.batchTranslate\",\"params\":{{\"texts\":[");
                                for (int i = 0; i < batch.Count; i++)
                                {
                                    if (i > 0) sb.Append(',');
                                    sb.Append('"').Append(EscapeJson(batch[i])).Append('"');
                                }
                                sb.Append("]}}");
                                await SendTextAsync(ws, sb.ToString(), ct);
                            }
                            else
                            {
                                await Task.Delay(60, ct);
                            }
                        }
                    }
                    catch
                    {
                        if (!_sidecarSpawned && targetPort == _wsPort && TrySpawnLocalSidecar())
                        {
                            sidecarBootRetries = 40;
                            targetPort = sidecarPort;
                            await Task.Delay(350, ct);
                        }
                        else if (sidecarBootRetries > 0)
                        {
                            sidecarBootRetries--;
                            targetPort = sidecarPort;
                            await Task.Delay(350, ct);
                        }
                        else
                        {
                            targetPort = (targetPort == _wsPort) ? sidecarPort : _wsPort;
                            await Task.Delay(1500, ct);
                        }
                    }
                }
            }
        }

        private static void ParseBulkDict(string json)
        {
            var m = Regex.Match(json, "\"dict\"\\s*:\\s*\\{(.*)\\}\\s*\\}");
            if (!m.Success) return;
            var pairs = Regex.Matches(m.Groups[1].Value, "\"((?:\\\\.|[^\"])*)\"\\s*:\\s*\"((?:\\\\.|[^\"])*)\"");
            foreach (Match p in pairs)
            {
                try
                {
                    var k = Regex.Unescape(p.Groups[1].Value);
                    var v = Regex.Unescape(p.Groups[2].Value);
                    if (!string.IsNullOrEmpty(k) && !string.IsNullOrEmpty(v)) Cache[k] = v;
                }
                catch { }
            }
            RefreshTrackedTexts();
        }

        private static void ParseTranslations(List<string> batch, string json)
        {
            var m = Regex.Match(json, "\"translations\"\\s*:\\s*\\[(.*)\\]");
            if (!m.Success) return;
            var matches = Regex.Matches(m.Groups[1].Value, "\"((?:\\\\.|[^\"])*)\"");
            bool updated = false;
            for (int i = 0; i < batch.Count && i < matches.Count; i++)
            {
                var val = Regex.Unescape(matches[i].Groups[1].Value);
                if (!string.IsNullOrEmpty(val))
                {
                    Cache[batch[i]] = val;
                    updated = true;
                }
            }
            if (updated) RefreshTrackedTexts();
        }

        private static string EscapeJson(string s) =>
            (s ?? "").Replace("\\", "\\\\").Replace("\"", "\\\"").Replace("\n", "\\n").Replace("\r", "\\r");

        private static Task SendTextAsync(ClientWebSocket ws, string text, CancellationToken ct)
        {
            var bytes = Encoding.UTF8.GetBytes(text);
            return ws.SendAsync(new ArraySegment<byte>(bytes), WebSocketMessageType.Text, true, ct);
        }

        private static async Task<string> ReceiveTextAsync(ClientWebSocket ws, CancellationToken ct)
        {
            var buf = new byte[8192];
            var sb = new StringBuilder();
            WebSocketReceiveResult res;
            do
            {
                res = await ws.ReceiveAsync(new ArraySegment<byte>(buf), ct);
                sb.Append(Encoding.UTF8.GetString(buf, 0, res.Count));
            } while (!res.EndOfMessage);
            return sb.ToString();
        }
    }

    internal static class UguiTextPatch
    {
        public static void Prefix(object __instance, ref string value)
        {
            var orig = value;
            var res = TCNextUnityPlugin.TranslateIfCached(value);
            if (res == orig && !string.IsNullOrWhiteSpace(orig))
            {
                TCNextUnityPlugin.TrackComponent(__instance, orig);
            }
            value = res;
        }
    }

    internal static class TmpSetTextPatch
    {
        public static void Prefix(object __instance, ref string sourceText)
        {
            var orig = sourceText;
            var res = TCNextUnityPlugin.TranslateIfCached(sourceText);
            if (res == orig && !string.IsNullOrWhiteSpace(orig))
            {
                TCNextUnityPlugin.TrackComponent(__instance, orig);
            }
            sourceText = res;
        }
    }
}
