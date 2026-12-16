# Trans Console (TC-Next) Ren'Py 7 / 8 兼容 Hook (Python 2.7 & Python 3.9+ 双兼容)
init -999 python:
    import base64
    import hashlib
    import json
    import os
    import socket
    import struct
    import threading
    import time

    _tc_port = __TC_WS_PORT__
    _tc_token = "__TC_AUTH_TOKEN__"
    _tc_game_id = "__TC_GAME_ID__"
    _tc_cache = {}
    _tc_pending = set()
    _tc_lock = threading.Lock()
    _tc_req_seq = 1

    def _tc_is_str(s):
        try:
            return isinstance(s, basestring)
        except NameError:
            return isinstance(s, str)

    def _ws_send_frame(sock, text_str):
        payload = text_str.encode("utf-8") if not isinstance(text_str, bytes) else text_str
        mask = os.urandom(4)
        length = len(payload)
        header = bytearray([0x81])
        if length < 126:
            header.append(0x80 | length)
        elif length < 65536:
            header.append(0x80 | 126)
            header.extend(struct.pack(">H", length))
        else:
            header.append(0x80 | 127)
            header.extend(struct.pack(">Q", length))
        header.extend(mask)
        masked = bytearray(len(payload))
        for i, b in enumerate(bytearray(payload)):
            masked[i] = b ^ bytearray(mask)[i % 4]
        sock.sendall(header + masked)

    def _ws_recv_frame(sock):
        def _recv_exact(n):
            buf = b""
            while len(buf) < n:
                chunk = sock.recv(n - len(buf))
                if not chunk:
                    raise EOFError("ws closed")
                buf += chunk
            return buf

        h = bytearray(_recv_exact(2))
        length = h[1] & 0x7F
        if length == 126:
            length = struct.unpack(">H", _recv_exact(2))[0]
        elif length == 127:
            length = struct.unpack(">Q", _recv_exact(8))[0]
        if h[1] & 0x80:
            mask = bytearray(_recv_exact(4))
            raw = bytearray(_recv_exact(length))
            for i in range(length):
                raw[i] ^= mask[i % 4]
            return raw.decode("utf-8", "replace")
        return _recv_exact(length).decode("utf-8", "replace")

    def _tc_try_spawn_sidecar():
        try:
            import subprocess
            roots = []
            try:
                if hasattr(config, "basedir") and config.basedir:
                    roots.append(config.basedir)
            except Exception:
                pass
            roots.append(os.getcwd())
            exe_name = "tc-next.exe" if os.name == "nt" else "tc-next"
            for r in roots:
                sub_dir = os.path.join(r, ".tcnext")
                sub_exe = os.path.join(sub_dir, exe_name)
                if os.path.exists(sub_exe):
                    subprocess.Popen([sub_exe, "--port", "28766", "--parent-pid", str(os.getpid()), "--minimized"], cwd=sub_dir)
                    return True
        except Exception:
            pass
        return False

    def _tc_worker():
        global _tc_req_seq
        target_port = _tc_port
        sidecar_port = 28765 if _tc_port == 28766 else 28766
        sidecar_started = False
        sidecar_boot_retries = 0
        while True:
            sock = None
            try:
                sock = socket.create_connection(("127.0.0.1", target_port), timeout=5)
                sidecar_boot_retries = 0
                key = base64.b64encode(os.urandom(16)).decode("ascii")
                req = (
                    "GET / HTTP/1.1\r\n"
                    "Host: 127.0.0.1:%d\r\n"
                    "Upgrade: websocket\r\n"
                    "Connection: Upgrade\r\n"
                    "Sec-WebSocket-Key: %s\r\n"
                    "Sec-WebSocket-Version: 13\r\n\r\n"
                ) % (target_port, key)
                sock.sendall(req.encode("ascii"))
                resp = b""
                while b"\r\n\r\n" not in resp:
                    resp += sock.recv(1024)

                hello = json.dumps({
                    "id": "0",
                    "method": "hello",
                    "params": {
                        "authToken": _tc_token,
                        "engine": "renpy",
                        "gameName": getattr(config, "name", "RenPyGame"),
                        "gameId": _tc_game_id if not _tc_game_id.startswith("__TC_") else getattr(config, "save_directory", "renpy_default")[-16:]
                    }
                })
                _ws_send_frame(sock, hello)
                _ws_recv_frame(sock)

                while True:
                    batch = []
                    with _tc_lock:
                        if _tc_pending:
                            batch = list(_tc_pending)[:16]
                            for t in batch:
                                _tc_pending.discard(t)
                    if batch:
                        _tc_req_seq += 1
                        rpc = json.dumps({
                            "id": str(_tc_req_seq),
                            "method": "text.batchTranslate",
                            "params": {"texts": batch}
                        })
                        _ws_send_frame(sock, rpc)
                        reply = json.loads(_ws_recv_frame(sock))
                        trans = reply.get("result", {}).get("translations", [])
                        for idx, src in enumerate(batch):
                            if idx < len(trans) and trans[idx]:
                                _tc_cache[src] = trans[idx]
                    else:
                        # 非阻塞检查服务端主动下发指令（单句精修 / 变量修改）
                        sock.settimeout(0.08)
                        try:
                            push_raw = _ws_recv_frame(sock)
                            push = json.loads(push_raw)
                            pm = push.get("method", "")
                            pp = push.get("params", {})
                            if pm == "text.bulkCache" and isinstance(pp.get("dict"), dict):
                                _tc_cache.update(pp["dict"])
                            elif pm == "text.patchSingle" and pp.get("source") and pp.get("translated"):
                                _tc_cache[pp["source"]] = pp["translated"]
                            elif pm == "mod.setVariable" and pp.get("id") is not None:
                                setattr(renpy.store, str(pp["id"]), pp.get("value"))
                            elif pm == "mod.setSwitch" and pp.get("id") is not None:
                                setattr(renpy.store, str(pp["id"]), bool(pp.get("value")))
                            elif pm == "mod.getSnapshot":
                                vars_list = []
                                sw_list = []
                                for k, v in list(vars(renpy.store).items()):
                                    if k.startswith("_") or k in ("config", "renpy", "store", "persistent"):
                                        continue
                                    if isinstance(v, bool):
                                        sw_list.append({"id": k, "name": k, "value": v})
                                    elif isinstance(v, (int, float)):
                                        vars_list.append({"id": k, "name": k, "value": v})
                                snap_msg = json.dumps({
                                    "id": "snap",
                                    "method": "mod.snapshot",
                                    "params": {
                                        "gold": 0,
                                        "actors": [],
                                        "switches": sw_list[:300],
                                        "variables": vars_list[:300],
                                        "items": []
                                    }
                                })
                                _ws_send_frame(sock, snap_msg)
                        except socket.timeout:
                            pass
                        finally:
                            sock.settimeout(10)
            except Exception:
                if sock:
                    try:
                        sock.close()
                    except Exception:
                        pass
                if not sidecar_started and target_port == _tc_port and _tc_try_spawn_sidecar():
                    sidecar_started = True
                    sidecar_boot_retries = 40
                    target_port = sidecar_port
                    time.sleep(0.35)
                elif sidecar_boot_retries > 0:
                    sidecar_boot_retries -= 1
                    target_port = sidecar_port
                    time.sleep(0.35)
                else:
                    target_port = sidecar_port if target_port == _tc_port else _tc_port
                    time.sleep(1.5)

    _t = threading.Thread(target=_tc_worker)
    _t.daemon = True
    _t.start()

    def _tc_translate_filter(s):
        if not s or not _tc_is_str(s):
            return s
        stripped = s.strip()
        if not stripped:
            return s
        if s in _tc_cache:
            return _tc_cache[s]
        with _tc_lock:
            _tc_pending.add(s)
        return s

    if hasattr(config, "say_menu_text_filter"):
        _orig_filter = config.say_menu_text_filter
        def _combined_filter(s):
            if _orig_filter:
                s = _orig_filter(s)
            return _tc_translate_filter(s)
        config.say_menu_text_filter = _combined_filter

    if hasattr(config, "replace_text"):
        _orig_replace = config.replace_text
        def _combined_replace(s):
            if _orig_replace:
                s = _orig_replace(s)
            return _tc_translate_filter(s)
        config.replace_text = _combined_replace

init 999 python:
    # 游戏脚本加载完成后，后台预扫描全剧本 Say/Menu 节点入队预翻译，减少首句延迟
    def _tc_prescan_script():
        try:
            stmts = getattr(getattr(renpy, "game", None), "script", None)
            all_stmts = getattr(stmts, "all_stmts", None)
            if not all_stmts:
                return
            for node in all_stmts:
                what = getattr(node, "what", None)
                if what and _tc_is_str(what) and what.strip():
                    with _tc_lock:
                        if what not in _tc_cache:
                            _tc_pending.add(what)
                items = getattr(node, "items", None)
                if items:
                    for it in items:
                        if isinstance(it, (list, tuple)) and len(it) > 0 and it[0] and _tc_is_str(it[0]):
                            with _tc_lock:
                                if it[0] not in _tc_cache:
                                    _tc_pending.add(it[0])
        except Exception:
            pass

    _tc_prescan_script()
