use crate::cache::TranslationCache;
use crate::models::{TranslationEntry, TranslatorConfig, WsStatusPayload};
use crate::translator::translate_batch_with_context;
use chrono::Local;
use futures_util::{SinkExt, StreamExt};
use reqwest::Client;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU16, Ordering};
use std::sync::Arc;
use tauri::{AppHandle, Emitter};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::{mpsc, oneshot, Notify, RwLock};
use tokio_tungstenite::{accept_async, tungstenite::Message};

pub struct AppSharedState {
    pub ws_port: AtomicU16,
    pub http_port: AtomicU16,
    pub auth_token: String,
    pub app_data_dir: std::path::PathBuf,
    pub config_path: std::path::PathBuf,
    pub config: RwLock<TranslatorConfig>,
    pub cache: Arc<TranslationCache>,
    pub http: Client,
    pub connected_client: RwLock<Option<String>>,
    pub connected_engine: RwLock<Option<String>>,
    pub active_game_id: RwLock<String>,
    pub client_tx: RwLock<Option<mpsc::UnboundedSender<String>>>,
    pub mem_session: std::sync::Mutex<Option<crate::mem_scanner::MemScanSession>>,
    pub context_window: RwLock<Vec<(String, String)>>,
    pub pretranslate_cancel: AtomicBool,
    pub agent_cancel: AtomicBool,
    pub agent_cancel_notify: Arc<Notify>,
    pub runtime_scan_tx: std::sync::Mutex<Option<oneshot::Sender<Vec<String>>>>,
    pub logger: Arc<crate::debug_log::DebugLogger>,
    /// 实时翻译在途去重表：防止同一句短时间内重复并发打向模型接口
    pub in_flight: tokio::sync::Mutex<HashMap<String, Arc<Notify>>>,
    /// 游戏场景代次：玩家切到新场景后，自动丢弃尚未发出的过旧场景堆积请求
    pub live_scene_epoch: std::sync::atomic::AtomicU64,
    /// 实时翻译运行状态：0 = running（自动翻译），1 = paused（仅复用缓存，暂停新请求），2 = stopped（完全停止实时翻译）
    pub live_translate_mode: std::sync::atomic::AtomicU8,
}

impl AppSharedState {
    pub fn live_mode_str(&self) -> &'static str {
        match self.live_translate_mode.load(Ordering::Relaxed) {
            1 => "paused",
            2 => "stopped",
            _ => "running",
        }
    }

    pub fn set_live_mode_str(&self, mode: &str) -> &'static str {
        let code = match mode {
            "paused" => 1,
            "stopped" => 2,
            _ => 0,
        };
        self.live_translate_mode.store(code, Ordering::Relaxed);
        self.live_mode_str()
    }

    pub fn status(&self) -> WsStatusPayload {
        let port = self.ws_port.load(Ordering::Relaxed);
        WsStatusPayload {
            listening: port > 0,
            port,
            auth_token: self.auth_token.clone(),
            connected_client: self.connected_client.try_read().ok().and_then(|g| g.clone()),
            connected_engine: self.connected_engine.try_read().ok().and_then(|g| g.clone()),
        }
    }
}

pub async fn start_ws_server(
    app: AppHandle,
    state: Arc<AppSharedState>,
    preferred_port: u16,
) -> Result<u16, String> {
    let listener = match TcpListener::bind(format!("127.0.0.1:{preferred_port}")).await {
        Ok(l) => l,
        Err(_) => TcpListener::bind("127.0.0.1:0")
            .await
            .map_err(|e| format!("绑定本地 WebSocket 端口失败: {e}"))?,
    };
    let port = listener
        .local_addr()
        .map_err(|e| e.to_string())?
        .port();

    tokio::spawn(async move {
        while let Ok((stream, addr)) = listener.accept().await {
            let app_c = app.clone();
            let state_c = state.clone();
            state_c.logger.info(Some(&app_c), "WS", format!("收到本地连接: {addr}"));
            tokio::spawn(async move {
                if let Err(e) = handle_connection(app_c.clone(), state_c.clone(), stream).await {
                    state_c.logger.warn(Some(&app_c), "WS", format!("连接关闭 ({addr}): {e}"));
                }
            });
        }
    });

    Ok(port)
}

async fn handle_connection(
    app: AppHandle,
    state: Arc<AppSharedState>,
    stream: tokio::net::TcpStream,
) -> Result<(), String> {
    let ws_stream = accept_async(stream)
        .await
        .map_err(|e| format!("WS 握手失败: {e}"))?;
    let (mut write, mut read) = ws_stream.split();
    let (tx, mut rx) = mpsc::unbounded_channel::<String>();

    let writer_task = tokio::spawn(async move {
        while let Some(msg) = rx.recv().await {
            if write.send(Message::Text(msg.into())).await.is_err() {
                break;
            }
        }
    });

    let mut authed = false;

    while let Some(Ok(msg)) = read.next().await {
        if !msg.is_text() {
            continue;
        }
        let Ok(payload) = serde_json::from_str::<Value>(msg.to_text().unwrap_or_default()) else {
            continue;
        };
        let method = payload["method"].as_str().unwrap_or_default();
        let req_id = payload["id"].clone();

        if !authed {
            if method == "hello" {
                let token = payload["params"]["authToken"].as_str().unwrap_or_default();
                if token != state.auth_token {
                    state.logger.error(
                        Some(&app),
                        "WS",
                        "握手拒绝: authToken 不匹配（游戏目录可能残留旧版挂载，请先卸载还原再重挂）",
                    );
                    let _ = app.emit(
                        "translation:error",
                        "检测到游戏尝试接入但 authToken 不匹配（可能是旧版挂载残留），请先点击「卸载还原」再重新挂载。".to_string(),
                    );
                    let _ = tx.send(json!({ "id": req_id, "error": "invalid authToken" }).to_string());
                    break;
                }
                authed = true;
                let client_name = payload["params"]["gameName"].as_str().unwrap_or("Game").to_string();
                let engine_name = payload["params"]["engine"].as_str().unwrap_or("unknown").to_string();
                let game_id = payload["params"]["gameId"].as_str().unwrap_or("default").to_string();
                state.logger.info(
                    Some(&app),
                    "WS",
                    format!("握手成功: client={client_name}, engine={engine_name}, gameId={game_id}"),
                );

                *state.connected_client.write().await = Some(client_name);
                *state.connected_engine.write().await = Some(engine_name);
                *state.active_game_id.write().await = game_id.clone();
                *state.client_tx.write().await = Some(tx.clone());

                let _ = app.emit("ws:status", state.status());
                let _ = tx.send(json!({ "id": req_id, "result": { "ok": true } }).to_string());

                // 握手成功后立即将 SQLite 中该游戏已有的全部离线译文一次性下发给游戏端内存缓存
                let target_lang = state.config.read().await.target_lang.clone();
                if let Ok(existing_dict) = state.cache.export_json(&game_id, &target_lang) {
                    if !existing_dict.is_empty() {
                        let _ = tx.send(
                            json!({
                                "id": "bulk_cache",
                                "method": "text.bulkCache",
                                "params": { "dict": existing_dict }
                            })
                            .to_string(),
                        );
                    }
                }
            }
            continue;
        }

        if method == "text.batchTranslate" {
            let texts: Vec<String> = payload["params"]["texts"]
                .as_array()
                .map(|arr| {
                    arr.iter()
                        .filter_map(|v| v.as_str().map(|s| s.to_string()))
                        .collect()
                })
                .unwrap_or_default();
            let req_epoch = payload["params"]["sceneEpoch"].as_u64().unwrap_or(0);
            if req_epoch > 0 {
                state.live_scene_epoch.fetch_max(req_epoch, Ordering::Relaxed);
            }

            // 异步并发处理实时翻译请求，绝不阻塞 WebSocket 读取循环，确保玩家切换画面时立刻响应新文本
            let app_c = app.clone();
            let state_c = state.clone();
            let tx_c = tx.clone();
            let req_id_c = req_id.clone();

            tokio::spawn(async move {
                let mode = state_c.live_translate_mode.load(Ordering::Relaxed);
                // stopped (2): 完全停止实时翻译，直接原样返回并带 paused 标记，防止客户端将词条拉黑进 skip_cache
                if mode == 2 {
                    let _ = tx_c.send(
                        json!({ "id": req_id_c, "result": { "paused": true, "translations": texts } })
                            .to_string(),
                    );
                    return;
                }

                let game_id = state_c.active_game_id.read().await.clone();
                let config = state_c.config.read().await.clone();
                let target_lang = config.target_lang.clone();

                // paused (1): 仅命中本地缓存即时回填，未命中词条不向模型发送新请求
                if mode == 1 {
                    let results: Vec<String> = texts
                        .iter()
                        .map(|t| {
                            state_c
                                .cache
                                .get(&game_id, t, &target_lang)
                                .unwrap_or_else(|| t.clone())
                        })
                        .collect();
                    let _ = tx_c.send(
                        json!({ "id": req_id_c, "result": { "paused": true, "translations": results } })
                            .to_string(),
                    );
                    return;
                }

                let mut results = vec![String::new(); texts.len()];
                let mut missing_indices = Vec::new();
                let mut missing_texts = Vec::new();
                let mut waiters: Vec<(usize, String, Arc<Notify>)> = Vec::new();
                let mut owned_keys: Vec<String> = Vec::new();

                // 若玩家已跳至 2 个以上新场景，放弃尚未开始翻译的陈旧批次（仅回填缓存命中），避免旧场景拖慢新画面
                let cur_epoch = state_c.live_scene_epoch.load(Ordering::Relaxed);
                let is_stale_scene = req_epoch > 0 && req_epoch + 1 < cur_epoch;

                {
                    let mut inflight = state_c.in_flight.lock().await;
                    for (idx, text) in texts.iter().enumerate() {
                        // 1. 优先命中统一缓存，0 延迟返回，不占翻译管线
                        if let Some(cached) = state_c.cache.get(&game_id, text, &target_lang) {
                            results[idx] = cached;
                            continue;
                        }
                        // 2. 已是中文/目标语言或过旧场景陈旧批次，直接透传不占管线
                        if is_stale_scene
                            || crate::translator::is_already_target_language(
                                text,
                                &config.source_lang,
                                &target_lang,
                            )
                        {
                            results[idx] = text.clone();
                            continue;
                        }
                        let key = format!("{game_id}|{target_lang}|{text}");
                        if let Some(notify) = inflight.get(&key) {
                            waiters.push((idx, text.clone(), notify.clone()));
                        } else {
                            let notify = Arc::new(Notify::new());
                            inflight.insert(key.clone(), notify);
                            owned_keys.push(key);
                            missing_indices.push(idx);
                            missing_texts.push(text.clone());
                        }
                    }
                }

                if !missing_texts.is_empty() {
                    let ctx_snapshot = state_c.context_window.read().await.clone();
                    match translate_batch_with_context(&state_c.http, &config, &missing_texts, &ctx_snapshot).await {
                        Ok(translated_list) => {
                            let provider_label = format!("{:?}", config.active_provider);
                            let mut to_cache = Vec::with_capacity(translated_list.len());
                            let mut fresh_entries = Vec::with_capacity(translated_list.len());
                            let now_ts = Local::now().format("%H:%M:%S").to_string();

                            let mut ctx_write = state_c.context_window.write().await;
                            for (pos, trans) in translated_list.into_iter().enumerate() {
                                let orig_idx = missing_indices[pos];
                                let src = &texts[orig_idx];
                                results[orig_idx] = trans.clone();
                                // 拒绝将空值或模型拒答写入持久化缓存
                                if !trans.trim().is_empty() && !crate::translator::is_llm_refusal(src, &trans) {
                                    to_cache.push((src.clone(), trans.clone()));
                                    ctx_write.push((src.clone(), trans.clone()));
                                    if ctx_write.len() > 6 {
                                        ctx_write.remove(0);
                                    }
                                    fresh_entries.push(TranslationEntry {
                                        source: src.clone(),
                                        translated: trans,
                                        provider: provider_label.clone(),
                                        cached: false,
                                        timestamp: now_ts.clone(),
                                    });
                                }
                            }
                            drop(ctx_write);

                            let _ = state_c.cache.put_batch(&game_id, &target_lang, &provider_label, &to_cache);
                            if !fresh_entries.is_empty() {
                                let _ = app_c.emit("translation:batch", &fresh_entries);
                            }
                        }
                        Err(err) => {
                            state_c.logger.error(Some(&app_c), "TRANSLATE", format!("实时翻译失败: {err}"));
                            let _ = app_c.emit("translation:error", err.clone());
                            for pos in missing_indices {
                                results[pos] = texts[pos].clone();
                            }
                        }
                    }

                    // 唤醒所有等待同一批词条的并发请求
                    let mut inflight = state_c.in_flight.lock().await;
                    for key in owned_keys {
                        if let Some(n) = inflight.remove(&key) {
                            n.notify_waiters();
                        }
                    }
                }

                // 回收在途去重等待的结果
                for (idx, text, notify) in waiters {
                    let _ = tokio::time::timeout(std::time::Duration::from_secs(15), notify.notified()).await;
                    results[idx] = state_c
                        .cache
                        .get(&game_id, &text, &target_lang)
                        .unwrap_or(text);
                }

                let _ = tx_c.send(json!({ "id": req_id_c, "result": { "translations": results } }).to_string());
            });
        } else if method == "mod.stateUpdate" {
            let _ = app.emit("mod:state", payload["params"].clone());
        } else if method == "mod.snapshot" {
            let scene = payload["params"]["sceneName"].as_str().unwrap_or("unknown");
            let actors_n = payload["params"]["actors"].as_array().map(|a| a.len()).unwrap_or(0);
            let maps_n = payload["params"]["maps"].as_array().map(|a| a.len()).unwrap_or(0);
            state.logger.info(
                Some(&app),
                "MOD",
                format!("收到修改器快照: scene={scene}, actors={actors_n}, maps={maps_n}"),
            );
            let _ = app.emit("mod:snapshot", payload["params"].clone());
        } else if method == "mod.notice" {
            let msg_txt = payload["params"]["message"].as_str().unwrap_or("");
            state.logger.warn(Some(&app), "MOD", format!("游戏端提示: {msg_txt}"));
            let _ = app.emit("mod:notice", payload["params"].clone());
        } else if method == "scan.dataResult" {
            let texts: Vec<String> = payload["params"]["texts"]
                .as_array()
                .map(|arr| {
                    arr.iter()
                        .filter_map(|v| v.as_str().map(|s| s.to_string()))
                        .collect()
                })
                .unwrap_or_default();
            if let Ok(mut guard) = state.runtime_scan_tx.lock() {
                if let Some(sender) = guard.take() {
                    let _ = sender.send(texts);
                }
            }
        }
    }

    if authed {
        state.logger.info(Some(&app), "WS", "游戏客户端已断开 WebSocket 连接");
    }
    *state.connected_client.write().await = None;
    *state.connected_engine.write().await = None;
    *state.client_tx.write().await = None;
    let _ = app.emit("ws:status", state.status());
    writer_task.abort();
    Ok(())
}

/// 为 XUnity.AutoTranslator (CustomTranslate Endpoint) 提供本地 HTTP 翻译服务
/// 请求格式: GET /xuat?text=<urlencoded>&game_id=<optional>
pub async fn start_xuat_http_server(
    app: AppHandle,
    state: Arc<AppSharedState>,
    preferred_port: u16,
) -> Result<u16, String> {
    let listener = match TcpListener::bind(format!("127.0.0.1:{preferred_port}")).await {
        Ok(l) => l,
        Err(_) => TcpListener::bind("127.0.0.1:0")
            .await
            .map_err(|e| format!("绑定 XUAT HTTP 端口失败: {e}"))?,
    };
    let port = listener.local_addr().map_err(|e| e.to_string())?.port();

    tokio::spawn(async move {
        while let Ok((stream, _addr)) = listener.accept().await {
            let app_c = app.clone();
            let state_c = state.clone();
            tokio::spawn(async move {
                let _ = handle_http_request(app_c, state_c, stream).await;
            });
        }
    });

    Ok(port)
}

fn percent_decode(input: &str) -> String {
    let mut bytes = Vec::with_capacity(input.len());
    let raw = input.as_bytes();
    let mut i = 0;
    while i < raw.len() {
        if raw[i] == b'+' {
            bytes.push(b' ');
            i += 1;
        } else if raw[i] == b'%' && i + 2 < raw.len() {
            if let (Some(h), Some(l)) = (
                (raw[i + 1] as char).to_digit(16),
                (raw[i + 2] as char).to_digit(16),
            ) {
                bytes.push(((h << 4) | l) as u8);
                i += 3;
                continue;
            }
            bytes.push(raw[i]);
            i += 1;
        } else {
            bytes.push(raw[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&bytes).to_string()
}

async fn handle_http_request(
    app: AppHandle,
    state: Arc<AppSharedState>,
    mut stream: tokio::net::TcpStream,
) -> Result<(), String> {
    let mut buf = vec![0u8; 32768];
    let n = stream.read(&mut buf).await.map_err(|e| e.to_string())?;
    if n == 0 {
        return Ok(());
    }
    let req_str = String::from_utf8_lossy(&buf[..n]);
    let first_line = req_str.lines().next().unwrap_or("");
    let path_and_query = first_line.split_whitespace().nth(1).unwrap_or("/");

    let mut text_param: Option<String> = None;
    let mut game_id_param: Option<String> = None;

    let (path_only, query_opt) = match path_and_query.split_once('?') {
        Some((p, q)) => (p, Some(q)),
        None => (path_and_query, None),
    };

    if let Some(rest) = path_only.strip_prefix("/xuat/") {
        let seg = rest.trim_matches('/');
        if !seg.is_empty() {
            game_id_param = Some(percent_decode(seg));
        }
    }

    if let Some(query) = query_opt {
        for pair in query.split('&') {
            if let Some((k, v)) = pair.split_once('=') {
                if k == "text" {
                    text_param = Some(percent_decode(v));
                } else if k == "game_id" && game_id_param.is_none() {
                    game_id_param = Some(percent_decode(v));
                }
            }
        }
    }

    let body = if let Some(text) = text_param.filter(|s| !s.trim().is_empty()) {
        let config = state.config.read().await.clone();
        let target_lang = config.target_lang.clone();
        let game_id = match game_id_param {
            Some(g) if !g.is_empty() => g,
            _ => state.active_game_id.read().await.clone(),
        };

        // Unity XUnity.AutoTranslator 通过 HTTP 接入时同步点亮顶部“已接入”状态
        let need_status_update = state.connected_client.read().await.is_none();
        if need_status_update {
            state.logger.info(
                Some(&app),
                "HTTP_XUAT",
                format!("检测到 Unity XUnity.AutoTranslator 接入: gameId={game_id}"),
            );
            *state.connected_client.write().await = Some(format!("Unity ({game_id})"));
            *state.connected_engine.write().await = Some("unity_xuat".to_string());
            *state.active_game_id.write().await = game_id.clone();
            let _ = app.emit("ws:status", state.status());
        }

        let live_mode = state.live_translate_mode.load(Ordering::Relaxed);
        if live_mode == 2 {
            text
        } else if let Some(hit) = state.cache.get(&game_id, &text, &target_lang) {
            let _ = app.emit(
                "translation:entry",
                TranslationEntry {
                    source: text,
                    translated: hit.clone(),
                    provider: "cache".to_string(),
                    cached: true,
                    timestamp: Local::now().format("%H:%M:%S").to_string(),
                },
            );
            hit
        } else if live_mode == 1 {
            text
        } else {
            let ctx_snapshot = state.context_window.read().await.clone();
            match translate_batch_with_context(&state.http, &config, &[text.clone()], &ctx_snapshot).await {
                Ok(mut list) if !list.is_empty() => {
                    let trans = list.remove(0);
                    let provider_label = format!("{:?}", config.active_provider);
                    let _ = state
                        .cache
                        .put(&game_id, &text, &trans, &target_lang, &provider_label);
                    {
                        let mut ctx_write = state.context_window.write().await;
                        ctx_write.push((text.clone(), trans.clone()));
                        if ctx_write.len() > 6 {
                            ctx_write.remove(0);
                        }
                    }
                    let _ = app.emit(
                        "translation:entry",
                        TranslationEntry {
                            source: text,
                            translated: trans.clone(),
                            provider: provider_label,
                            cached: false,
                            timestamp: Local::now().format("%H:%M:%S").to_string(),
                        },
                    );
                    trans
                }
                Ok(_) => text,
                Err(err) => {
                    let _ = app.emit("translation:error", err);
                    text
                }
            }
        }
    } else {
        "TC-Next XUAT Endpoint Ready".to_string()
    };

    let body_bytes = body.as_bytes();
    let header = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body_bytes.len()
    );
    stream.write_all(header.as_bytes()).await.map_err(|e| e.to_string())?;
    stream.write_all(body_bytes).await.map_err(|e| e.to_string())?;
    Ok(())
}
