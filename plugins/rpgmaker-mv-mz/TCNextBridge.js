/*:
 * @plugindesc Trans Console (TC-Next) Runtime Bridge (RPG Maker MV / MZ)
 * @author Trans Console (TC-Next)
 */
(function () {
    'use strict';

    var WS_PORT = __TC_WS_PORT__;
    var AUTH_TOKEN = '__TC_AUTH_TOKEN__';
    var FIXED_GAME_ID = '__TC_GAME_ID__';
    var IS_MZ = typeof Utils !== 'undefined' && Utils.RPGMAKER_NAME === 'MZ';

    var ws = null;
    var reqSeq = 1;
    var pendingRequests = {};
    var translationCache = Object.create(null);
    var pendingTextsMap = Object.create(null);
    var pendingHighList = [];
    var pendingLookaheadList = [];
    var inFlightHigh = 0;
    var inFlightLow = 0;
    var sceneEpoch = 1;
    var flushTimer = null;
    var MAX_PENDING_HIGH = 24;
    var MAX_PENDING_LOOKAHEAD = 16;
    var trackedBitmaps = [];
    var inWindowDrawDepth = 0;

    function totalPendingCount() {
        return pendingHighList.length + pendingLookaheadList.length;
    }

    function addPendingText(t, highPriority) {
        if (pendingTextsMap[t]) return;
        pendingTextsMap[t] = true;
        if (highPriority) {
            // 当前画面正在渲染的文字插入队首优先翻译，超限时淘汰最旧条目
            pendingHighList.unshift(t);
            while (pendingHighList.length > MAX_PENDING_HIGH) {
                var dropped = pendingHighList.pop();
                if (dropped) delete pendingTextsMap[dropped];
            }
        } else {
            // 前后页预读放低优先级队列，严格限制长度绝不下钻全库
            if (pendingLookaheadList.length >= MAX_PENDING_LOOKAHEAD) {
                var old = pendingLookaheadList.shift();
                if (old) delete pendingTextsMap[old];
            }
            pendingLookaheadList.push(t);
        }
    }

    function onSceneChanged() {
        sceneEpoch++;
        trackedBitmaps = [];
        // 切换界面/场景时立刻淘汰旧画面积压，仅保留最多 2 条保证前后连贯
        while (pendingHighList.length > 2) {
            var d1 = pendingHighList.pop();
            if (d1) delete pendingTextsMap[d1];
        }
        while (pendingLookaheadList.length > 0) {
            var d2 = pendingLookaheadList.pop();
            if (d2) delete pendingTextsMap[d2];
        }
    }

    function shallowCopy(obj) {
        var res = {};
        if (!obj) return res;
        var keys = Object.keys(obj);
        for (var i = 0; i < keys.length; i++) {
            res[keys[i]] = obj[keys[i]];
        }
        return res;
    }

    function assignObj(target, src) {
        if (!src) return target;
        var keys = Object.keys(src);
        for (var i = 0; i < keys.length; i++) {
            target[keys[i]] = src[keys[i]];
        }
        return target;
    }

    function resolveGameRoots() {
        var roots = [];
        try {
            if (typeof process !== 'undefined') {
                var path = require('path');
                if (process.execPath) roots.push(path.dirname(process.execPath));
                if (process.cwd) {
                    var c = process.cwd();
                    if (roots.indexOf(c) === -1) roots.push(c);
                }
            }
        } catch (e) {}
        return roots;
    }

    // 优先同步加载随游戏目录导出的离线汉化字典（脱离主程序也可直接汉化）
    (function loadOfflineDict() {
        try {
            if (typeof require === 'function') {
                var fs = require('fs');
                var path = require('path');
                var roots = resolveGameRoots();
                for (var r = 0; r < roots.length; r++) {
                    var candidates = [
                        path.join(roots[r], 'js', 'plugins', 'tc_next_dict.json'),
                        path.join(roots[r], 'www', 'js', 'plugins', 'tc_next_dict.json'),
                        path.join(roots[r], '.tcnext', 'tc_next_dict.json')
                    ];
                    for (var i = 0; i < candidates.length; i++) {
                        if (fs.existsSync(candidates[i])) {
                            var parsed = JSON.parse(fs.readFileSync(candidates[i], 'utf8'));
                            Object.keys(parsed).forEach(function (k) {
                                translationCache[k] = parsed[k];
                            });
                            return;
                        }
                    }
                }
            }
        } catch (e) {}
    })();

    var speedMultiplier = 1;
    var speedAccum = 0;
    var godModeEnabled = false;
    var oneHitKillEnabled = false;
    var throughEnabled = false;
    var noEncounterEnabled = false;
    var customMoveSpeed = 0;
    var displayOpts = { fontScale: 100, customFont: '', wordWrap: true, hideErrors: false };

    function injectFontFace(fontUrl, familyName) {
        try {
            if (!document || !document.head) return;
            var styleId = 'tc-next-font-style';
            var el = document.getElementById(styleId);
            if (!el) {
                el = document.createElement('style');
                el.id = styleId;
                document.head.appendChild(el);
            }
            el.textContent = "@font-face { font-family: '" + familyName + "'; src: url('" + fontUrl + "'); }";

            // 同步向 MV (Graphics.loadFont) 或 MZ (FontManager.load) 注册字体，防止“字体未定义/未加载”报错
            if (IS_MZ && typeof FontManager !== 'undefined' && FontManager.load) {
                var fileName = fontUrl.split('/').pop();
                try { FontManager.load(familyName, fileName); } catch (e1) {}
                try { FontManager.load('rmmz-mainfont', fileName); } catch (e2) {}
            } else if (!IS_MZ && typeof Graphics !== 'undefined' && Graphics.loadFont) {
                try { Graphics.loadFont(familyName, fontUrl); } catch (e3) {}
            }
        } catch (e) {}
    }

    (function autoDetectDeployedFont() {
        try {
            if (typeof require === 'function') {
                var fs = require('fs');
                var path = require('path');
                var exts = ['ttf', 'otf', 'ttc', 'woff2'];
                var roots = resolveGameRoots();
                for (var r = 0; r < roots.length; r++) {
                    for (var i = 0; i < exts.length; i++) {
                        var rel = 'fonts/tc_custom_font.' + exts[i];
                        if (fs.existsSync(path.join(roots[r], rel)) || fs.existsSync(path.join(roots[r], 'www', rel))) {
                            displayOpts.customFont = 'TCNextCustomFont';
                            setTimeout(function (u) { return function () { injectFontFace(u, 'TCNextCustomFont'); }; }(rel), 80);
                            return;
                        }
                    }
                }
            }
        } catch (e) {}
    })();

    // 在 Scene_Boot 阶段再次确保字体注册到引擎管理器
    if (typeof Scene_Boot !== 'undefined') {
        var _bootStart = Scene_Boot.prototype.start;
        if (_bootStart) {
            Scene_Boot.prototype.start = function () {
                if (displayOpts.customFont === 'TCNextCustomFont') {
                    injectFontFace('fonts/tc_custom_font.ttf', 'TCNextCustomFont');
                }
                return _bootStart.call(this);
            };
        }
    }

    function computeGameId() {
        if (FIXED_GAME_ID && FIXED_GAME_ID.indexOf('__TC_') !== 0) {
            return FIXED_GAME_ID;
        }
        try {
            var title = (typeof $dataSystem !== 'undefined' && $dataSystem && $dataSystem.gameTitle)
                ? $dataSystem.gameTitle
                : document.title || 'RPGMakerGame';
            return String(title).slice(0, 32);
        } catch (e) {
            return 'RPGMakerGame';
        }
    }

    var sidecarSpawned = false;
    var sidecarBootRetries = 0;

    function tryStartLocalSidecar() {
        if (sidecarSpawned || typeof require !== 'function') return false;
        try {
            var fs = require('fs');
            var path = require('path');
            var cp = require('child_process');
            var bin = process.platform === 'win32' ? 'tc-next.exe' : 'tc-next';
            var roots = resolveGameRoots();
            try {
                var resolvedDot = path.resolve('.');
                if (roots.indexOf(resolvedDot) === -1) roots.push(resolvedDot);
            } catch (e0) {}
            for (var r = 0; r < roots.length; r++) {
                var subPath = path.join(roots[r], '.tcnext', bin);
                if (fs.existsSync(subPath)) {
                    sidecarSpawned = true;
                    sidecarBootRetries = 40;
                    var child = cp.spawn(subPath, ['--port', '28766', '--parent-pid', String(process.pid), '--minimized'], {
                        cwd: path.dirname(subPath),
                        detached: true,
                        stdio: 'ignore',
                        windowsHide: false
                    });
                    if (child && child.unref) child.unref();
                    return true;
                }
            }
        } catch (e) {}
        return false;
    }

    var activeTargetPort = WS_PORT;
    var sidecarPort = (WS_PORT === 28766) ? 28765 : 28766;

    function connect() {
        try {
            ws = new WebSocket('ws://127.0.0.1:' + activeTargetPort);
        } catch (e) {
            setTimeout(connect, 1000);
            return;
        }

        ws.onopen = function () {
            sidecarBootRetries = 0;
            sendRpc('hello', {
                authToken: AUTH_TOKEN,
                engine: IS_MZ ? 'rpg_maker_mz' : 'rpg_maker_mv',
                gameName: computeGameId(),
                gameId: computeGameId()
            }, function () {
                if (totalPendingCount() > 0) {
                    scheduleFlush();
                }
            });
        };

        ws.onmessage = function (ev) {
            try {
                var msg = JSON.parse(ev.data);
                if (msg.id && pendingRequests[msg.id]) {
                    var cb = pendingRequests[msg.id];
                    delete pendingRequests[msg.id];
                    cb(msg.result, msg.error);
                    return;
                }
                if (msg.method) {
                    handleRpc(msg.method, msg.params || {});
                }
            } catch (e) {
                // ignore malformed frame
            }
        };

        ws.onclose = function () {
            ws = null;
            if (!sidecarSpawned && activeTargetPort === WS_PORT && tryStartLocalSidecar()) {
                activeTargetPort = sidecarPort;
                setTimeout(connect, 350);
                return;
            }
            if (sidecarBootRetries > 0) {
                sidecarBootRetries--;
                activeTargetPort = sidecarPort;
                setTimeout(connect, 350);
                return;
            }
            // 双端口交替探测（主程序 28765 与独立子体 28766），永不卡死在空端口
            activeTargetPort = (activeTargetPort === WS_PORT) ? sidecarPort : WS_PORT;
            setTimeout(connect, 1500);
        };
    }

    function sendRpc(method, params, cb) {
        if (!ws || ws.readyState !== 1) return;
        var id = String(reqSeq++);
        if (cb) pendingRequests[id] = cb;
        ws.send(JSON.stringify({ id: id, method: method, params: params }));
    }

    var translatedSet = Object.create(null);
    var refreshTimer = null;

    function applyCacheToDatabase(obj) {
        try {
            if (Array.isArray(obj)) {
                var fields = ['name', 'description', 'profile', 'nickname', 'message1', 'message2', 'message3', 'message4'];
                for (var i = 1; i < obj.length; i++) {
                    var row = obj[i];
                    if (!row || typeof row !== 'object') continue;
                    for (var f = 0; f < fields.length; f++) {
                        var key = fields[f];
                        if (typeof row[key] === 'string' && row[key].trim()) {
                            var origKey = '__tc_orig_' + key;
                            if (!row[origKey]) row[origKey] = row[key];
                            var tr = translationCache[row[origKey]];
                            if (tr) row[key] = tr;
                        }
                    }
                }
            } else if (obj && typeof obj === 'object' && obj.terms) {
                var termGroups = ['basic', 'commands', 'params'];
                for (var g = 0; g < termGroups.length; g++) {
                    var arr = obj.terms[termGroups[g]];
                    if (!Array.isArray(arr)) continue;
                    var origArrKey = '__tc_orig_' + termGroups[g];
                    if (!obj.terms[origArrKey]) obj.terms[origArrKey] = arr.slice();
                    for (var c = 0; c < arr.length; c++) {
                        var src = obj.terms[origArrKey][c];
                        if (typeof src === 'string' && translationCache[src]) {
                            arr[c] = translationCache[src];
                        }
                    }
                }
                if (obj.terms.messages && typeof obj.terms.messages === 'object') {
                    if (!obj.terms.__tc_orig_messages) {
                        obj.terms.__tc_orig_messages = shallowCopy(obj.terms.messages);
                    }
                    Object.keys(obj.terms.__tc_orig_messages).forEach(function (mk) {
                        var ms = obj.terms.__tc_orig_messages[mk];
                        if (typeof ms === 'string' && translationCache[ms]) {
                            obj.terms.messages[mk] = translationCache[ms];
                        }
                    });
                }
            }
        } catch (e) {}
    }

    function lookupParagraphTranslation(origJoined, origLines) {
        if (origJoined && translationCache[origJoined] && translationCache[origJoined] !== origJoined) {
            return translationCache[origJoined];
        }
        if (Array.isArray(origLines) && origLines.length > 0) {
            var anyChanged = false;
            var allFound = true;
            var mapped = origLines.map(function (ln) {
                if (!ln || !ln.trim()) return ln;
                if (translationCache[ln] && translationCache[ln] !== ln) {
                    anyChanged = true;
                    return translationCache[ln];
                }
                allFound = false;
                return ln;
            });
            if (anyChanged && allFound) return mapped.join('\n');
        }
        return null;
    }

    function liveRedrawMessageWindow(win) {
        if (!win || !win.visible || !win.contents) return;
        if (typeof win.isOpen === 'function' && !win.isOpen() && !(typeof win.isOpening === 'function' && win.isOpening())) {
            return;
        }
        // 同步刷新 MZ 说话人名框
        try {
            if (win._nameBoxWindow && typeof $gameMessage !== 'undefined' && $gameMessage && $gameMessage.__tcOrigSpeaker) {
                var spOrig = $gameMessage.__tcOrigSpeaker;
                var spTr = translationCache[spOrig];
                if (spTr && spTr !== spOrig && win._nameBoxWindow.__tcAppliedSpeaker !== spTr) {
                    win._nameBoxWindow.__tcAppliedSpeaker = spTr;
                    if (typeof win._nameBoxWindow.setName === 'function') {
                        win._nameBoxWindow.setName(spTr);
                    }
                }
            }
        } catch (eSp) {}

        if (win.__tcAppliedTranslation || !win.__tcOrigJoined) return;
        var newText = lookupParagraphTranslation(win.__tcOrigJoined, win.__tcOrigLines);
        if (!newText || newText === win.__tcOrigJoined) return;

        // 在当前已打开的对话框中就地瞬间替换成中文（静音、无闪烁、不跳过玩家翻页）
        var origPlaySe = (typeof AudioManager !== 'undefined' && AudioManager) ? AudioManager.playSe : null;
        var origStartWait = win.startWait;
        var origStartPause = win.startPause;
        var origWaitCount = win._waitCount || 0;
        var wasPaused = Boolean(win.pause);
        var wasWaitingText = Boolean(win._textState);
        try {
            if (origPlaySe) AudioManager.playSe = function () {};
            if (typeof win.startWait === 'function') win.startWait = function () {};
            if (typeof win.startPause === 'function') win.startPause = function () {};
            win._showFast = true;
            win._lineShowFast = true;
            win._waitCount = 0;

            if (IS_MZ && typeof win.createTextState === 'function') {
                win.contents.clear();
                if (typeof win.resetFontSettings === 'function') win.resetFontSettings();
                var startX = 0;
                try {
                    startX = typeof win.newLineX === 'function' ? win.newLineX({ rtl: false }) : 0;
                } catch (eX) {
                    startX = (typeof $gameMessage !== 'undefined' && $gameMessage && $gameMessage.faceName && $gameMessage.faceName()) ? 168 : 0;
                }
                var ts = win.createTextState(newText, startX, 0, 0);
                ts.startX = startX;
                win._textState = ts;
                if (typeof win.drawMessageFace === 'function') {
                    try { win.drawMessageFace(); } catch (eF) {}
                }
                var guard = 0;
                while (ts.index < ts.text.length && guard < 4096) {
                    win.processCharacter(ts);
                    guard++;
                }
                win._textState = null;
            } else if (typeof win.newPage === 'function' && typeof win.processCharacter === 'function') {
                var mvTs = { index: 0, text: win.convertEscapeCharacters(newText) };
                win._textState = mvTs;
                win.newPage(mvTs);
                var guardMv = 0;
                while (mvTs.index < mvTs.text.length && guardMv < 4096) {
                    win.processCharacter(mvTs);
                    guardMv++;
                }
                win._textState = null;
            }
            win.__tcAppliedTranslation = true;
            win._waitCount = 0;
            // 若原本正在等待玩家按键翻页，保持 pause=true 让玩家看完中文再按确认
            if (wasPaused || wasWaitingText) {
                win.pause = true;
            }
        } catch (eMsg) {
            win._waitCount = origWaitCount;
        } finally {
            if (origPlaySe) AudioManager.playSe = origPlaySe;
            if (origStartWait) win.startWait = origStartWait;
            if (origStartPause) win.startPause = origStartPause;
        }
    }

    function liveRedrawTrackedBitmaps() {
        for (var i = trackedBitmaps.length - 1; i >= 0; i--) {
            var bmp = trackedBitmaps[i];
            if (!bmp || !bmp.__tcDraws || bmp.__tcDraws.length === 0) {
                trackedBitmaps.splice(i, 1);
                continue;
            }
            var draws = bmp.__tcDraws;
            var remaining = [];
            for (var j = 0; j < draws.length; j++) {
                var d = draws[j];
                var tr = translationCache[d.orig];
                if (tr && tr !== d.orig) {
                    try {
                        var oldFace = bmp.fontFace;
                        var oldSize = bmp.fontSize;
                        var oldColor = bmp.textColor;
                        var oldOutColor = bmp.outlineColor;
                        var oldOutWidth = bmp.outlineWidth;
                        bmp.fontFace = d.fontFace;
                        bmp.fontSize = d.fontSize;
                        bmp.textColor = d.textColor;
                        bmp.outlineColor = d.outlineColor;
                        bmp.outlineWidth = d.outlineWidth;
                        var clearW = d.maxWidth && d.maxWidth > 0 ? d.maxWidth : bmp.width;
                        var clearH = d.lineHeight && d.lineHeight > 0 ? d.lineHeight : (d.fontSize + 8);
                        if (typeof bmp.clearRect === 'function') {
                            bmp.clearRect(d.x, d.y, clearW, clearH);
                        }
                        if (_origBitmapDrawText) {
                            _origBitmapDrawText.call(bmp, tr, d.x, d.y, d.maxWidth, d.lineHeight, d.align);
                        }
                        bmp.fontFace = oldFace;
                        bmp.fontSize = oldSize;
                        bmp.textColor = oldColor;
                        bmp.outlineColor = oldOutColor;
                        bmp.outlineWidth = oldOutWidth;
                    } catch (eB) {}
                } else {
                    remaining.push(d);
                }
            }
            bmp.__tcDraws = remaining;
            if (remaining.length === 0) trackedBitmaps.splice(i, 1);
        }
    }

    function walkAndRefreshWindows(container, depth) {
        if (!container || depth > 5 || !Array.isArray(container.children)) return;
        for (var i = 0; i < container.children.length; i++) {
            var child = container.children[i];
            if (!child || !child.visible) continue;
            if (typeof Window_Message !== 'undefined' && child instanceof Window_Message) {
                liveRedrawMessageWindow(child);
                continue;
            }
            if (typeof Window_ChoiceList !== 'undefined' && child instanceof Window_ChoiceList) {
                try {
                    if (typeof $gameMessage !== 'undefined' && $gameMessage && Array.isArray($gameMessage.__tcOrigChoices)) {
                        var updatedChoice = false;
                        for (var c = 0; c < $gameMessage.__tcOrigChoices.length; c++) {
                            var oc = $gameMessage.__tcOrigChoices[c];
                            if (translationCache[oc] && $gameMessage._choices[c] !== translationCache[oc]) {
                                $gameMessage._choices[c] = translationCache[oc];
                                updatedChoice = true;
                            }
                        }
                        if (updatedChoice) {
                            if (typeof child.refresh === 'function') child.refresh();
                            if (typeof child.updatePlacement === 'function') child.updatePlacement();
                        }
                    }
                } catch (eC) {}
                continue;
            }
            if (typeof Window_Help !== 'undefined' && child instanceof Window_Help) {
                try {
                    if (child.__tcOrigHelpText) {
                        var hTr = translationCache[child.__tcOrigHelpText];
                        if (hTr && hTr !== child._text) {
                            child.setText(hTr);
                        }
                    } else if (typeof child.refresh === 'function') {
                        child.refresh();
                    }
                } catch (eH) {}
                continue;
            }
            if (typeof Window_Base !== 'undefined' && child instanceof Window_Base) {
                if (typeof child.refresh === 'function') {
                    try { child.refresh(); } catch (eW) {}
                }
                continue;
            }
            walkAndRefreshWindows(child, depth + 1);
        }
    }

    function scheduleSceneRefresh() {
        if (refreshTimer) return;
        refreshTimer = setTimeout(function () {
            refreshTimer = null;
            try {
                if (typeof $dataSystem !== 'undefined' && $dataSystem) applyCacheToDatabase($dataSystem);
                if (typeof $dataItems !== 'undefined' && $dataItems) applyCacheToDatabase($dataItems);
                if (typeof $dataWeapons !== 'undefined' && $dataWeapons) applyCacheToDatabase($dataWeapons);
                if (typeof $dataArmors !== 'undefined' && $dataArmors) applyCacheToDatabase($dataArmors);
                if (typeof $dataSkills !== 'undefined' && $dataSkills) applyCacheToDatabase($dataSkills);
                if (typeof $dataActors !== 'undefined' && $dataActors) applyCacheToDatabase($dataActors);
                if (typeof $dataClasses !== 'undefined' && $dataClasses) applyCacheToDatabase($dataClasses);
                if (typeof $dataEnemies !== 'undefined' && $dataEnemies) applyCacheToDatabase($dataEnemies);

                if (typeof SceneManager !== 'undefined' && SceneManager._scene) {
                    walkAndRefreshWindows(SceneManager._scene, 0);
                }
                liveRedrawTrackedBitmaps();
            } catch (e) {}
        }, 30);
    }

    function dispatchBatch(isHighLane) {
        if (!ws || ws.readyState !== 1) return;
        var batch = [];
        var srcList = isHighLane ? pendingHighList : pendingLookaheadList;
        var maxBatch = isHighLane ? 8 : 6;
        while (batch.length < maxBatch && srcList.length > 0) {
            var item = srcList.shift();
            delete pendingTextsMap[item];
            if (!translationCache[item] && !translatedSet[item]) {
                batch.push(item);
            }
        }
        if (batch.length === 0) return;

        if (isHighLane) inFlightHigh++;
        else inFlightLow++;
        var batchEpoch = sceneEpoch;
        sendRpc('text.batchTranslate', { sceneEpoch: batchEpoch, texts: batch }, function (res) {
            if (isHighLane) inFlightHigh = Math.max(0, inFlightHigh - 1);
            else inFlightLow = Math.max(0, inFlightLow - 1);

            if (res && !res.paused && Array.isArray(res.translations)) {
                var changed = false;
                for (var i = 0; i < batch.length; i++) {
                    var orig = batch[i];
                    var tr = res.translations[i];
                    if (tr && tr !== orig) {
                        translationCache[orig] = tr;
                        translatedSet[tr] = true;
                        // 多行对白译文行数一致时同步填充单行缓存，确保 Game_Message.add 也能 0ms 命中
                        if (orig.indexOf('\n') !== -1 && tr.indexOf('\n') !== -1) {
                            var oLines = orig.split('\n');
                            var tLines = tr.split('\n');
                            if (oLines.length === tLines.length) {
                                for (var k = 0; k < oLines.length; k++) {
                                    if (oLines[k].trim() && tLines[k].trim()) {
                                        translationCache[oLines[k]] = tLines[k];
                                        translatedSet[tLines[k]] = true;
                                    }
                                }
                            }
                        }
                        changed = true;
                    }
                }
                if (changed) scheduleSceneRefresh();
            }
            if (totalPendingCount() > 0) {
                scheduleFlush();
            }
        });
    }

    function scheduleFlush() {
        if (flushTimer || totalPendingCount() === 0) return;
        flushTimer = setTimeout(function () {
            flushTimer = null;
            if (!ws || ws.readyState !== 1) return;
            // 当前画面独占 4 条高速通道（10ms 极速发包），绝不被后台预读阻塞
            while (pendingHighList.length > 0 && inFlightHigh < 4) {
                dispatchBatch(true);
            }
            // 仅当当前画面全部发出后，最多用 1 条低优通道做 ±2 页对话预读
            if (pendingHighList.length === 0 && pendingLookaheadList.length > 0 && inFlightLow < 1) {
                dispatchBatch(false);
            }
        }, 10);
    }

    function translateSync(text, highPriority) {
        if (typeof text !== 'string' || !text.trim()) return text;
        if (/^[\d\s.,:/+\-%()[\]{}!！?？~～・…―—_]+$/.test(text)) return text;
        var trimmed = text.trim();
        if (trimmed === 'HP' || trimmed === 'MP' || trimmed === 'TP' || trimmed === 'LV' || trimmed === 'Lv' || trimmed === 'EXP' || trimmed === 'OK' || trimmed === 'ON' || trimmed === 'OFF') {
            return text;
        }
        if (translatedSet[text]) return text;
        if (translationCache[text]) return translationCache[text];
        var isHigh = (highPriority !== false);

        // 多行文本兜底：如果整段尚未命中，尝试逐行查缓存拼接，同时仍将整段入队做上下文润色
        if (text.indexOf('\n') !== -1) {
            var lines = text.split('\n');
            var hitAny = false;
            var mapped = lines.map(function (ln) {
                if (translationCache[ln]) {
                    hitAny = true;
                    return translationCache[ln];
                }
                return ln;
            });
            addPendingText(text, isHigh);
            scheduleFlush();
            if (hitAny) return mapped.join('\n');
            return text;
        }

        addPendingText(text, isHigh);
        scheduleFlush();
        return text;
    }

    // Hook Bitmap.drawText：兜底直接绘制在 Sprite.bitmap 上的自定义标题/HUD 插件，译文返回后可就地重绘
    var _origBitmapDrawText = (typeof Bitmap !== 'undefined' && Bitmap.prototype && Bitmap.prototype.drawText)
        ? Bitmap.prototype.drawText
        : null;
    if (_origBitmapDrawText) {
        Bitmap.prototype.drawText = function (text, x, y, maxWidth, lineHeight, align) {
            try {
                if (inWindowDrawDepth === 0 && typeof text === 'string' && text.trim()) {
                    var orig = text;
                    var tr = translateSync(orig, true);
                    if (tr !== orig) {
                        text = tr;
                    } else if (!translatedSet[orig] && !/^[\d\s.,:/+\-%()[\]{}!！?？~～・…―—_]+$/.test(orig)) {
                        if (!this.__tcDraws) this.__tcDraws = [];
                        if (this.__tcDraws.length < 24) {
                            this.__tcDraws.push({
                                orig: orig,
                                x: x,
                                y: y,
                                maxWidth: maxWidth,
                                lineHeight: lineHeight,
                                align: align,
                                fontFace: this.fontFace,
                                fontSize: this.fontSize,
                                textColor: this.textColor,
                                outlineColor: this.outlineColor,
                                outlineWidth: this.outlineWidth
                            });
                            if (trackedBitmaps.indexOf(this) === -1) {
                                trackedBitmaps.push(this);
                                if (trackedBitmaps.length > 16) trackedBitmaps.shift();
                            }
                        }
                    }
                }
            } catch (e) {}
            return _origBitmapDrawText.call(this, text, x, y, maxWidth, lineHeight, align);
        };
    }

    // Hook Window_Base 文本绘制与字体/字号控制（兼容 MV 与 MZ 双代 API，带防御性守卫）
    if (typeof Window_Base !== 'undefined') {
        var _drawText = Window_Base.prototype.drawText;
        if (_drawText) {
            Window_Base.prototype.drawText = function (text, x, y, maxWidth, align) {
                try {
                    if (typeof text === 'string') text = translateSync(text, true);
                } catch (e) {}
                inWindowDrawDepth++;
                try {
                    return _drawText.call(this, text, x, y, maxWidth, align);
                } finally {
                    inWindowDrawDepth--;
                }
            };
        }

        var _convertEscape = Window_Base.prototype.convertEscapeCharacters;
        if (_convertEscape) {
            Window_Base.prototype.convertEscapeCharacters = function (text) {
                try {
                    if (typeof text === 'string') text = translateSync(text, true);
                } catch (e) {}
                return _convertEscape.call(this, text);
            };
        }

        // RPG Maker MV 字体钩子
        if (!IS_MZ) {
            var _stdFontSize = Window_Base.prototype.standardFontSize;
            if (_stdFontSize) {
                Window_Base.prototype.standardFontSize = function () {
                    var base = _stdFontSize.call(this);
                    return Math.max(12, Math.round((Number(base) || 28) * (displayOpts.fontScale / 100)));
                };
            }

            var _stdFontFace = Window_Base.prototype.standardFontFace;
            if (_stdFontFace) {
                Window_Base.prototype.standardFontFace = function () {
                    return displayOpts.customFont ? displayOpts.customFont : _stdFontFace.call(this);
                };
            }
        }

        // 实装长句自动换行 (兼容 MV contentsWidth 与 MZ innerWidth)
        var _processNormalChar = Window_Base.prototype.processNormalCharacter;
        if (_processNormalChar) {
            Window_Base.prototype.processNormalCharacter = function (textState) {
                try {
                    if (displayOpts.wordWrap && textState && typeof textState.text === 'string') {
                        var maxW = typeof this.innerWidth === 'number'
                            ? this.innerWidth
                            : (typeof this.contentsWidth === 'function' ? this.contentsWidth() : 0);
                        var c = textState.text[textState.index];
                        if (maxW > 0 && c && c !== '\n' && c !== '\r' && this.contents) {
                            var w = this.textWidth(c);
                            if (textState.x + w > maxW) {
                                this.processNewLine(textState);
                            }
                        }
                    }
                } catch (e) {}
                _processNormalChar.call(this, textState);
            };
        }
    }

    // RPG Maker MZ 专属字体钩子 ($gameSystem.mainFontFace / mainFontSize)
    if (IS_MZ && typeof Game_System !== 'undefined') {
        var _mainFontFace = Game_System.prototype.mainFontFace;
        if (_mainFontFace) {
            Game_System.prototype.mainFontFace = function () {
                if (displayOpts.customFont) {
                    return displayOpts.customFont + ', ' + _mainFontFace.call(this);
                }
                return _mainFontFace.call(this);
            };
        }

        var _mainFontSize = Game_System.prototype.mainFontSize;
        if (_mainFontSize) {
            Game_System.prototype.mainFontSize = function () {
                var base = _mainFontSize.call(this);
                return Math.max(12, Math.round((Number(base) || 26) * (displayOpts.fontScale / 100)));
            };
        }
    }

    // DataManager.onLoad：实时模式下完全不发启动后台请求，仅将已有本地缓存 0 延迟回填数据库！
    // 所有可见画面文字（标题按钮、菜单、对话、道具说明）由实际渲染时的 Hook 零竞争独占高速通道。
    if (typeof DataManager !== 'undefined') {
        var _dmOnLoad = DataManager.onLoad;
        if (_dmOnLoad) {
            DataManager.onLoad = function (object) {
                _dmOnLoad.call(this, object);
                try {
                    applyCacheToDatabase(object);
                } catch (e) {}
            };
        }
    }

    // Hook Window_Help（记住原文，译文返回后立即就地替换说明栏）
    if (typeof Window_Help !== 'undefined' && Window_Help.prototype.setText) {
        var _helpSetText = Window_Help.prototype.setText;
        Window_Help.prototype.setText = function (text) {
            try {
                if (typeof text === 'string') {
                    if (!translatedSet[text]) this.__tcOrigHelpText = text;
                    text = translateSync(text, true);
                }
            } catch (e) {}
            return _helpSetText.call(this, text);
        };
    }

    // Hook Game_Message（记录每页原始文本/说话人/选项，供 Window_Message 与 Window_ChoiceList 译文回传后立即就地替换）
    if (typeof Game_Message !== 'undefined') {
        var _gmClear = Game_Message.prototype.clear;
        if (_gmClear) {
            Game_Message.prototype.clear = function () {
                this.__tcOrigTexts = [];
                this.__tcOrigSpeaker = '';
                this.__tcOrigChoices = null;
                return _gmClear.call(this);
            };
        }
        var _gmAdd = Game_Message.prototype.add;
        if (_gmAdd) {
            Game_Message.prototype.add = function (text) {
                try {
                    if (typeof text === 'string') {
                        if (!Array.isArray(this.__tcOrigTexts)) this.__tcOrigTexts = [];
                        this.__tcOrigTexts.push(text);
                        text = translateSync(text, true);
                    }
                } catch (e) {}
                return _gmAdd.call(this, text);
            };
        }
        var _gmSetSpeaker = Game_Message.prototype.setSpeakerName;
        if (_gmSetSpeaker) {
            Game_Message.prototype.setSpeakerName = function (speakerName) {
                try {
                    if (typeof speakerName === 'string') {
                        this.__tcOrigSpeaker = speakerName;
                        speakerName = translateSync(speakerName, true);
                    }
                } catch (e) {}
                return _gmSetSpeaker.call(this, speakerName);
            };
        }
        var _gmSetChoices = Game_Message.prototype.setChoices;
        if (_gmSetChoices) {
            Game_Message.prototype.setChoices = function (choices, defaultType, cancelType) {
                try {
                    if (Array.isArray(choices)) {
                        this.__tcOrigChoices = choices.slice();
                        choices = choices.map(function (c) {
                            return typeof c === 'string' ? translateSync(c, true) : c;
                        });
                    }
                } catch (e) {}
                return _gmSetChoices.call(this, choices, defaultType, cancelType);
            };
        }
    }

    // Hook Window_Message.startMessage（绑定本页原文快照，支持译文返回时就地热替换为中文）
    if (typeof Window_Message !== 'undefined' && Window_Message.prototype.startMessage) {
        var _wmStart = Window_Message.prototype.startMessage;
        Window_Message.prototype.startMessage = function () {
            try {
                if (typeof $gameMessage !== 'undefined' && $gameMessage && Array.isArray($gameMessage.__tcOrigTexts)) {
                    var origLines = $gameMessage.__tcOrigTexts.slice();
                    var origJoined = origLines.join('\n');
                    this.__tcOrigLines = origLines;
                    this.__tcOrigJoined = origJoined;
                    var hit = lookupParagraphTranslation(origJoined, origLines);
                    this.__tcAppliedTranslation = Boolean(hit && hit !== origJoined);
                    if (!this.__tcAppliedTranslation && origJoined.trim()) {
                        translateSync(origJoined, true);
                    }
                    if (this._nameBoxWindow) {
                        this._nameBoxWindow.__tcAppliedSpeaker = null;
                    }
                } else {
                    this.__tcOrigLines = null;
                    this.__tcOrigJoined = '';
                    this.__tcAppliedTranslation = true;
                }
            } catch (e) {}
            return _wmStart.call(this);
        };
    }

    // 精准 +2 页局部预读（绝不扫描整图！且整段合拼发送，不再把同一页重复拆成单行+整段浪费 3 倍时间）
    if (typeof Game_Interpreter !== 'undefined' && Game_Interpreter.prototype.command101) {
        var _cmd101 = Game_Interpreter.prototype.command101;
        Game_Interpreter.prototype.command101 = function () {
            try {
                var list = this._list;
                var startIdx = typeof this._index === 'number' ? this._index : 0;
                if (Array.isArray(list) && startIdx >= 0) {
                    var pagesSeen = 0;
                    var maxSteps = Math.min(list.length, startIdx + 30);
                    var i = startIdx;
                    var curPageBlock = [];
                    var flushPage = function (pIdx) {
                        if (curPageBlock.length === 0) return;
                        var joined = curPageBlock.join('\n');
                        // 当前页 (pIdx === 1) 走高优通道，紧邻的后 2 页 (pIdx === 2, 3) 走低优预读
                        translateSync(joined, pIdx <= 1);
                        curPageBlock = [];
                    };
                    while (i < maxSteps && pagesSeen <= 3) {
                        var cmd = list[i];
                        if (!cmd || !cmd.parameters) { i++; continue; }
                        if (cmd.code === 101) {
                            flushPage(pagesSeen);
                            pagesSeen++;
                            if (pagesSeen > 3) break;
                            if (typeof cmd.parameters[4] === 'string' && cmd.parameters[4].trim()) {
                                translateSync(cmd.parameters[4], pagesSeen <= 1);
                            }
                            i++;
                        } else if (cmd.code === 401 || cmd.code === 405) {
                            var ln = cmd.parameters[0];
                            if (typeof ln === 'string' && ln.trim()) {
                                curPageBlock.push(ln);
                            }
                            i++;
                        } else if (cmd.code === 102 && Array.isArray(cmd.parameters[0])) {
                            flushPage(pagesSeen);
                            cmd.parameters[0].forEach(function (ch) {
                                if (typeof ch === 'string' && ch.trim()) {
                                    translateSync(ch, pagesSeen <= 1);
                                }
                            });
                            break;
                        } else if (cmd.code === 0 || cmd.code === 115 || cmd.code === 117 || cmd.code === 201) {
                            break;
                        } else {
                            i++;
                        }
                    }
                    flushPage(pagesSeen);
                }
            } catch (e) {}
            return _cmd101.apply(this, arguments);
        };
    }

    function collectSnapshot() {
        var sceneName = 'Unknown';
        var inBattle = false;
        var onTitle = false;
        try {
            if (typeof SceneManager !== 'undefined' && SceneManager._scene) {
                sceneName = (SceneManager._scene.constructor && SceneManager._scene.constructor.name) || 'Scene';
                if (typeof Scene_Battle !== 'undefined' && SceneManager._scene instanceof Scene_Battle) {
                    inBattle = true;
                }
                if (typeof Scene_Title !== 'undefined' && SceneManager._scene instanceof Scene_Title) {
                    onTitle = true;
                }
            }
        } catch (e) {}

        var ready = !onTitle && typeof $gameParty !== 'undefined' && !!$gameParty && typeof $gameActors !== 'undefined' && !!$gameActors;
        var gold = ready ? $gameParty.gold() : 0;
        var actors = [];
        if (ready) {
            $gameParty.members().forEach(function (a) {
                if (!a) return;
                actors.push({
                    id: a.actorId(),
                    name: a.name(),
                    level: a.level,
                    exp: a.currentExp(),
                    hp: a.hp,
                    mhp: a.mhp,
                    mp: a.mp,
                    mmp: a.mmp,
                    atk: a.atk,
                    def: a.def,
                    mat: a.mat,
                    mdf: a.mdf,
                    agi: a.agi,
                    luk: a.luk
                });
            });
        }
        var switches = [];
        if (typeof $dataSystem !== 'undefined' && $dataSystem && $dataSystem.switches) {
            var swLimit = Math.min($dataSystem.switches.length, 1501);
            for (var i = 1; i < swLimit; i++) {
                var swName = $dataSystem.switches[i] || '';
                var swVal = (typeof $gameSwitches !== 'undefined' && $gameSwitches) ? $gameSwitches.value(i) : false;
                if (swName || swVal) {
                    switches.push({ id: i, name: swName, value: swVal });
                }
            }
        }
        var variables = [];
        if (typeof $dataSystem !== 'undefined' && $dataSystem && $dataSystem.variables) {
            var varLimit = Math.min($dataSystem.variables.length, 1501);
            for (var j = 1; j < varLimit; j++) {
                var varName = $dataSystem.variables[j] || '';
                var varVal = (typeof $gameVariables !== 'undefined' && $gameVariables) ? $gameVariables.value(j) : 0;
                if (varName || varVal !== 0) {
                    variables.push({ id: j, name: varName, value: varVal });
                }
            }
        }
        var items = [];
        if (typeof $dataItems !== 'undefined' && $dataItems) {
            for (var k = 1; k < Math.min($dataItems.length, 1501); k++) {
                var it = $dataItems[k];
                if (it && it.name) {
                    items.push({ id: k, name: it.name, count: ready ? $gameParty.numItems(it) : 0, kind: 'item' });
                }
            }
        }
        var weapons = [];
        if (typeof $dataWeapons !== 'undefined' && $dataWeapons) {
            for (var w = 1; w < Math.min($dataWeapons.length, 1501); w++) {
                var wp = $dataWeapons[w];
                if (wp && wp.name) {
                    weapons.push({ id: w, name: wp.name, count: ready ? $gameParty.numItems(wp) : 0, kind: 'weapon' });
                }
            }
        }
        var armors = [];
        if (typeof $dataArmors !== 'undefined' && $dataArmors) {
            for (var ar = 1; ar < Math.min($dataArmors.length, 1501); ar++) {
                var arm = $dataArmors[ar];
                if (arm && arm.name) {
                    armors.push({ id: ar, name: arm.name, count: ready ? $gameParty.numItems(arm) : 0, kind: 'armor' });
                }
            }
        }
        var maps = [];
        if (typeof $dataMapInfos !== 'undefined' && Array.isArray($dataMapInfos)) {
            for (var mi = 1; mi < $dataMapInfos.length; mi++) {
                var info = $dataMapInfos[mi];
                if (info && info.id) {
                    maps.push({ id: info.id, name: info.name || ('Map ' + info.id) });
                }
            }
        }
        var currentMap = null;
        if (ready && typeof $gameMap !== 'undefined' && $gameMap && typeof $gamePlayer !== 'undefined' && $gamePlayer) {
            var curId = $gameMap.mapId();
            if (curId > 0) {
                var curInfo = (typeof $dataMapInfos !== 'undefined' && $dataMapInfos) ? $dataMapInfos[curId] : null;
                currentMap = {
                    id: curId,
                    name: (curInfo && curInfo.name) || $gameMap.displayName() || '',
                    x: $gamePlayer.x,
                    y: $gamePlayer.y
                };
            }
        }
        return {
            ready: ready,
            sceneName: sceneName,
            inBattle: inBattle,
            gold: gold,
            actors: actors,
            switches: switches,
            variables: variables,
            items: items,
            weapons: weapons,
            armors: armors,
            maps: maps,
            currentMap: currentMap,
            states: {
                godMode: godModeEnabled,
                oneHitKill: oneHitKillEnabled,
                through: throughEnabled,
                noEncounter: noEncounterEnabled,
                speed: speedMultiplier,
                moveSpeed: customMoveSpeed > 0 ? customMoveSpeed : 4
            }
        };
    }

    function extractAllGameDataForScan(doneCb) {
        var seen = Object.create(null);
        var out = [];
        function addStr(s) {
            if (typeof s !== 'string') return;
            var t = s.trim();
            if (!t) return;
            if (/^[\d\s.,:/+\-%()[\]{}!！?？~～・…―—_]+$/.test(t)) return;
            if (/^(EV0|EV1|MAP0)[A-Za-z0-9_]*$/.test(t)) return;
            if (!seen[s]) { seen[s] = true; out.push(s); }
        }
        function scanEventList(list) {
            if (!Array.isArray(list)) return;
            for (var i = 0; i < list.length; i++) {
                var cmd = list[i];
                if (!cmd || !cmd.parameters) continue;
                if (cmd.code === 401 || cmd.code === 405) {
                    var block = [];
                    var code = cmd.code;
                    while (i < list.length && list[i] && list[i].code === code && list[i].parameters && typeof list[i].parameters[0] === 'string') {
                        block.push(list[i].parameters[0]);
                        addStr(list[i].parameters[0]);
                        i++;
                    }
                    if (block.length > 1) addStr(block.join('\n'));
                    i--;
                } else if (cmd.code === 101 && typeof cmd.parameters[4] === 'string') {
                    addStr(cmd.parameters[4]);
                } else if (cmd.code === 102 && Array.isArray(cmd.parameters[0])) {
                    cmd.parameters[0].forEach(addStr);
                }
            }
        }
        function scanJsonFile(fname, data) {
            if (!data) return;
            var low = String(fname).toLowerCase();
            if (low === 'mapinfos.json' || low === 'tilesets.json' || low === 'animations.json') return;
            if (low === 'system.json') {
                addStr(data.gameTitle);
                addStr(data.currencyUnit);
                ['elements', 'equipTypes', 'skillTypes', 'weaponTypes', 'armorTypes'].forEach(function (k) {
                    if (Array.isArray(data[k])) data[k].forEach(addStr);
                });
                if (data.terms) {
                    ['basic', 'commands', 'params'].forEach(function (k) {
                        if (Array.isArray(data.terms[k])) data.terms[k].forEach(addStr);
                    });
                    if (data.terms.messages) {
                        Object.keys(data.terms.messages).forEach(function (mk) { addStr(data.terms.messages[mk]); });
                    }
                }
                return;
            }
            if (low.indexOf('map') === 0) {
                addStr(data.displayName);
                if (Array.isArray(data.events)) {
                    data.events.forEach(function (ev) {
                        if (ev && Array.isArray(ev.pages)) {
                            ev.pages.forEach(function (p) { if (p) scanEventList(p.list); });
                        }
                    });
                }
                return;
            }
            if (low === 'commonevents.json' && Array.isArray(data)) {
                data.forEach(function (ce) { if (ce) scanEventList(ce.list); });
                return;
            }
            if (low === 'troops.json' && Array.isArray(data)) {
                data.forEach(function (tr) {
                    if (tr && Array.isArray(tr.pages)) tr.pages.forEach(function (p) { if (p) scanEventList(p.list); });
                });
                return;
            }
            if (Array.isArray(data)) {
                var fields = ['name', 'nickname', 'description', 'profile', 'message1', 'message2', 'message3', 'message4'];
                for (var i = 1; i < data.length; i++) {
                    var row = data[i];
                    if (!row || typeof row !== 'object') continue;
                    for (var f = 0; f < fields.length; f++) addStr(row[fields[f]]);
                }
            }
        }

        // 优先走 Node fs（穿透 Enigma Virtual Box / MoleBox 虚拟文件系统）
        try {
            if (typeof require === 'function') {
                var fs = require('fs');
                var path = require('path');
                var roots = resolveGameRoots();
                var dataDir = null;
                for (var r = 0; r < roots.length; r++) {
                    var c1 = path.join(roots[r], 'data');
                    var c2 = path.join(roots[r], 'www', 'data');
                    if (fs.existsSync(c1)) { dataDir = c1; break; }
                    if (fs.existsSync(c2)) { dataDir = c2; break; }
                }
                if (dataDir) {
                    var files = fs.readdirSync(dataDir).filter(function (f) { return /\.json$/i.test(f); });
                    files.sort();
                    files.forEach(function (fname) {
                        try {
                            var raw = fs.readFileSync(path.join(dataDir, fname), 'utf8').replace(/^\uFEFF/, '');
                            scanJsonFile(fname, JSON.parse(raw));
                        } catch (e1) {}
                    });
                    if (out.length > 0) {
                        doneCb(out);
                        return;
                    }
                }
            }
        } catch (e) {}

        // 兜底：通过游戏自身的 XHR/fetch 读取 data/*.json
        var baseFiles = [
            'System.json', 'Actors.json', 'Classes.json', 'Skills.json',
            'Items.json', 'Weapons.json', 'Armors.json', 'Enemies.json',
            'States.json', 'CommonEvents.json', 'Troops.json'
        ];
        function fetchJson(file, cb) {
            try {
                var xhr = new XMLHttpRequest();
                xhr.open('GET', 'data/' + file, true);
                xhr.overrideMimeType('application/json');
                xhr.onload = function () {
                    try { cb(JSON.parse(xhr.responseText.replace(/^\uFEFF/, ''))); } catch (e) { cb(null); }
                };
                xhr.onerror = function () { cb(null); };
                xhr.send();
            } catch (e) { cb(null); }
        }
        fetchJson('MapInfos.json', function (infos) {
            if (Array.isArray(infos)) {
                infos.forEach(function (info) {
                    if (info && info.id) {
                        var num = String(info.id);
                        while (num.length < 3) num = '0' + num;
                        baseFiles.push('Map' + num + '.json');
                    }
                });
            }
            var idx = 0;
            function next() {
                if (idx >= baseFiles.length) {
                    doneCb(out);
                    return;
                }
                var f = baseFiles[idx++];
                fetchJson(f, function (parsed) {
                    if (parsed) scanJsonFile(f, parsed);
                    next();
                });
            }
            next();
        });
    }

    function handleRpc(method, params) {
        if (method === 'scan.extractAllData') {
            extractAllGameDataForScan(function (texts) {
                sendRpc('scan.dataResult', { texts: texts });
            });
            return;
        }
        if (method === 'text.resume') {
            scheduleSceneRefresh();
            return;
        }
        if (method === 'text.bulkCache' && params.dict) {
            Object.keys(params.dict).forEach(function (k) {
                translationCache[k] = params.dict[k];
                translatedSet[params.dict[k]] = true;
            });
            scheduleSceneRefresh();
            return;
        }
        if (method === 'text.patchSingle' && params.source && params.translated) {
            translationCache[params.source] = params.translated;
            translatedSet[params.translated] = true;
            scheduleSceneRefresh();
            return;
        }
        if (method === 'render.setDisplayOptions') {
            assignObj(displayOpts, params);
            return;
        }
        if (method === 'mod.getSnapshot') {
            sendRpc('mod.snapshot', collectSnapshot());
            return;
        }
        var onTitleCmd = typeof SceneManager !== 'undefined' && typeof Scene_Title !== 'undefined' && SceneManager._scene instanceof Scene_Title;
        var ready = !onTitleCmd && typeof $gameParty !== 'undefined' && !!$gameParty;
        if (method === 'mod.setGold') {
            if (!ready) { sendRpc('mod.notice', { kind: 'warn', message: '请先进入游戏或读取存档后再修改金币' }); return; }
            $gameParty._gold = Math.max(0, Number(params.value) || 0);
            sendRpc('mod.snapshot', collectSnapshot());
        } else if (method === 'mod.setSwitch') {
            if (typeof $gameSwitches === 'undefined' || !$gameSwitches) { sendRpc('mod.notice', { kind: 'warn', message: '请先进入游戏或读取存档后再修改开关' }); return; }
            $gameSwitches.setValue(Number(params.id), Boolean(params.value));
            sendRpc('mod.snapshot', collectSnapshot());
        } else if (method === 'mod.setVariable') {
            if (typeof $gameVariables === 'undefined' || !$gameVariables) { sendRpc('mod.notice', { kind: 'warn', message: '请先进入游戏或读取存档后再修改变量' }); return; }
            $gameVariables.setValue(Number(params.id), Number(params.value) || 0);
            sendRpc('mod.snapshot', collectSnapshot());
        } else if (method === 'mod.setSpeed') {
            speedMultiplier = Math.max(1, Math.min(8, Number(params.multiplier) || 1));
            speedAccum = 0;
        } else if (method === 'mod.setGodMode') {
            godModeEnabled = Boolean(params.enabled);
            if (godModeEnabled && ready) {
                $gameParty.members().forEach(function (a) { if (a) a.setHp(a.mhp); });
            }
        } else if (method === 'mod.setOneHitKill') {
            oneHitKillEnabled = Boolean(params.enabled);
        } else if (method === 'mod.setThrough') {
            throughEnabled = Boolean(params.enabled);
            if (typeof $gamePlayer !== 'undefined' && $gamePlayer) $gamePlayer.setThrough(throughEnabled);
        } else if (method === 'mod.setNoEncounter') {
            noEncounterEnabled = Boolean(params.enabled);
        } else if (method === 'mod.setMoveSpeed') {
            customMoveSpeed = Number(params.speed) || 0;
            if (customMoveSpeed > 0 && typeof $gamePlayer !== 'undefined' && $gamePlayer) {
                $gamePlayer.setMoveSpeed(customMoveSpeed);
            }
        } else if (method === 'mod.recoverAll') {
            if (!ready) { sendRpc('mod.notice', { kind: 'warn', message: '请先进入游戏或读取存档后再恢复状态' }); return; }
            $gameParty.members().forEach(function (actor) {
                if (actor && actor.recoverAll) actor.recoverAll();
            });
            sendRpc('mod.snapshot', collectSnapshot());
        } else if (method === 'mod.battleWin') {
            var isBattle = typeof SceneManager !== 'undefined' && typeof Scene_Battle !== 'undefined' && SceneManager._scene instanceof Scene_Battle;
            if (!isBattle) { sendRpc('mod.notice', { kind: 'warn', message: '当前不在战斗场景中' }); return; }
            try {
                if (typeof $gameTroop !== 'undefined' && $gameTroop) {
                    $gameTroop.members().forEach(function (e) {
                        if (e) { e.setHp(0); if (e.performCollapse) e.performCollapse(); }
                    });
                }
                if (typeof BattleManager !== 'undefined' && BattleManager.processVictory) {
                    BattleManager.processVictory();
                }
            } catch (ebw) {}
        } else if (method === 'mod.battleEscape') {
            var isBattleEsc = typeof SceneManager !== 'undefined' && typeof Scene_Battle !== 'undefined' && SceneManager._scene instanceof Scene_Battle;
            if (!isBattleEsc) { sendRpc('mod.notice', { kind: 'warn', message: '当前不在战斗场景中' }); return; }
            try {
                if (typeof BattleManager !== 'undefined' && BattleManager.processAbort) {
                    BattleManager.processAbort();
                } else if (typeof SceneManager !== 'undefined') {
                    SceneManager.pop();
                }
            } catch (ebe) {}
        } else if (method === 'mod.openSave') {
            if (!ready) { sendRpc('mod.notice', { kind: 'warn', message: '请先进入游戏读档后再打开存档界面' }); return; }
            if (typeof SceneManager !== 'undefined' && typeof Scene_Save !== 'undefined' && !(SceneManager._scene instanceof Scene_Save)) {
                SceneManager.push(Scene_Save);
            }
        } else if (method === 'mod.teleport') {
            var tMapId = Number(params.mapId) || 0;
            var tx = Number(params.x) || 0;
            var ty = Number(params.y) || 0;
            if (!ready || typeof $gamePlayer === 'undefined' || !$gamePlayer || tMapId <= 0) {
                sendRpc('mod.notice', { kind: 'warn', message: '请先进入地图并选择有效目标地图' });
                return;
            }
            $gamePlayer.reserveTransfer(tMapId, tx, ty, 2, 0);
            if (typeof SceneManager !== 'undefined' && typeof Scene_Map !== 'undefined' && !(SceneManager._scene instanceof Scene_Map)) {
                SceneManager.goto(Scene_Map);
            }
        } else if (method === 'mod.setActorStat') {
            if (!ready || typeof $gameActors === 'undefined' || !$gameActors) {
                sendRpc('mod.notice', { kind: 'warn', message: '请先进入游戏或读取存档后再修改角色属性' });
                return;
            }
            var actor = $gameActors.actor(Number(params.actorId));
            if (actor) {
                var st = String(params.stat || '');
                var sv = Number(params.value) || 0;
                if (st === 'level') actor.changeLevel(Math.max(1, sv), false);
                else if (st === 'exp') actor.changeExp(Math.max(0, sv), false);
                else if (st === 'hp') actor.setHp(sv);
                else if (st === 'mp') actor.setMp(sv);
                else if (st === 'addAllParams') {
                    var delta = sv > 0 ? sv : 100;
                    [2, 3, 4, 5, 6, 7].forEach(function (pid) { actor.addParam(pid, delta); });
                } else {
                    var pmap = { mhp: 0, mmp: 1, atk: 2, def: 3, mat: 4, mdf: 5, agi: 6, luk: 7 };
                    if (pmap[st] !== undefined) {
                        actor.addParam(pmap[st], sv - actor.param(pmap[st]));
                    }
                }
                sendRpc('mod.snapshot', collectSnapshot());
            }
        } else if (method === 'mod.setItem') {
            if (!ready || typeof $dataItems === 'undefined') { sendRpc('mod.notice', { kind: 'warn', message: '请先进入游戏或读取存档后再修改物品' }); return; }
            var item = $dataItems[Number(params.itemId)];
            if (item) {
                var diff = Math.max(0, Number(params.count) || 0) - $gameParty.numItems(item);
                $gameParty.gainItem(item, diff);
                sendRpc('mod.snapshot', collectSnapshot());
            }
        } else if (method === 'mod.setWeapon') {
            if (!ready || typeof $dataWeapons === 'undefined') { sendRpc('mod.notice', { kind: 'warn', message: '请先进入游戏或读取存档后再修改武器' }); return; }
            var wp = $dataWeapons[Number(params.itemId)];
            if (wp) {
                var wdiff = Math.max(0, Number(params.count) || 0) - $gameParty.numItems(wp);
                $gameParty.gainItem(wp, wdiff);
                sendRpc('mod.snapshot', collectSnapshot());
            }
        } else if (method === 'mod.setArmor') {
            if (!ready || typeof $dataArmors === 'undefined') { sendRpc('mod.notice', { kind: 'warn', message: '请先进入游戏或读取存档后再修改防具' }); return; }
            var arm = $dataArmors[Number(params.itemId)];
            if (arm) {
                var adiff = Math.max(0, Number(params.count) || 0) - $gameParty.numItems(arm);
                $gameParty.gainItem(arm, adiff);
                sendRpc('mod.snapshot', collectSnapshot());
            }
        } else if (method === 'mod.toggleAllSelfSwitch') {
            if (typeof $gameSelfSwitches === 'undefined' || typeof $gameMap === 'undefined' || !$gameMap) {
                sendRpc('mod.notice', { kind: 'warn', message: '请先进入地图后再操作独立开关' });
                return;
            }
            var mapId = $gameMap.mapId();
            var letter = String(params.letter || 'A');
            var val = Boolean(params.value);
            $gameMap.events().forEach(function (ev) {
                if (ev) $gameSelfSwitches.setValue([mapId, ev.eventId(), letter], val);
            });
        }
    }

    if (typeof SceneManager !== 'undefined') {
        ['goto', 'push', 'pop'].forEach(function (fnName) {
            var origFn = SceneManager[fnName];
            if (typeof origFn === 'function') {
                SceneManager[fnName] = function () {
                    onSceneChanged();
                    return origFn.apply(this, arguments);
                };
            }
        });
        var _updateMain = SceneManager.updateMain;
        SceneManager.updateMain = function () {
            _updateMain.call(this);
            if (speedMultiplier > 1) {
                speedAccum += (speedMultiplier - 1);
                var extra = Math.floor(speedAccum);
                speedAccum -= extra;
                for (var i = 0; i < extra; i++) {
                    if (this._scene && this._scene.update) this._scene.update();
                }
            }
        };
        var _catchException = SceneManager.catchException;
        SceneManager.catchException = function (e) {
            if (displayOpts.hideErrors) return;
            _catchException.call(this, e);
        };
    }

    if (typeof Game_BattlerBase !== 'undefined') {
        var _setHp = Game_BattlerBase.prototype.setHp;
        Game_BattlerBase.prototype.setHp = function (hp) {
            if (godModeEnabled && this.isActor && this.isActor() && hp < this.mhp) {
                return _setHp.call(this, this.mhp);
            }
            if (oneHitKillEnabled && this.isEnemy && this.isEnemy() && hp < this.hp) {
                return _setHp.call(this, 0);
            }
            return _setHp.call(this, hp);
        };
    }

    if (typeof Game_Battler !== 'undefined' && Game_Battler.prototype.addState) {
        var _addState = Game_Battler.prototype.addState;
        Game_Battler.prototype.addState = function (stateId) {
            if (godModeEnabled && this.isActor && this.isActor() && this.deathStateId && stateId === this.deathStateId()) {
                return;
            }
            return _addState.call(this, stateId);
        };
    }

    if (typeof Game_Player !== 'undefined') {
        var _canEncounter = Game_Player.prototype.canEncounter;
        Game_Player.prototype.canEncounter = function () {
            if (noEncounterEnabled) return false;
            return _canEncounter.call(this);
        };
        if (Game_Player.prototype.isDebugThrough) {
            var _isDebugThrough = Game_Player.prototype.isDebugThrough;
            Game_Player.prototype.isDebugThrough = function () {
                if (throughEnabled) return true;
                return _isDebugThrough.call(this);
            };
        }
        if (Game_Player.prototype.realMoveSpeed) {
            var _realMoveSpeed = Game_Player.prototype.realMoveSpeed;
            Game_Player.prototype.realMoveSpeed = function () {
                if (customMoveSpeed > 0) {
                    var sp = customMoveSpeed + (this.isDashing && this.isDashing() ? 1 : 0);
                    return sp > 7 ? 7 : sp;
                }
                return _realMoveSpeed.call(this);
            };
        }
    }

    connect();
})();
