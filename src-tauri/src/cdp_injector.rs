use futures_util::{SinkExt, StreamExt};
use reqwest::Client;
use serde_json::{json, Value};
use std::net::TcpListener;
use std::process::Command;
use std::time::Duration;
use tokio_tungstenite::{connect_async, tungstenite::Message};

fn find_free_port() -> Result<u16, String> {
    let listener = TcpListener::bind("127.0.0.1:0").map_err(|e| format!("分配调试端口失败: {e}"))?;
    let port = listener.local_addr().map_err(|e| e.to_string())?.port();
    Ok(port)
}

/// 通过 Chrome DevTools Protocol (CDP) 启动单文件封包 NW.js / RPG Maker 游戏并将桥接脚本直接注入内存
pub async fn launch_and_inject_cdp(
    http: &Client,
    exe_path: &str,
    ws_port: u16,
    auth_token: &str,
    bridge_js: &str,
) -> Result<String, String> {
    let cdp_port = find_free_port()?;
    let exe = std::path::Path::new(exe_path);
    let cwd = exe.parent().unwrap_or_else(|| std::path::Path::new("."));

    Command::new(exe_path)
        .arg(format!("--remote-debugging-port={cdp_port}"))
        .current_dir(cwd)
        .spawn()
        .map_err(|e| format!("启动游戏进程失败: {e}"))?;

    let list_url = format!("http://127.0.0.1:{cdp_port}/json/list");
    let mut ws_debug_url: Option<String> = None;

    for _ in 0..30 {
        tokio::time::sleep(Duration::from_millis(500)).await;
        if let Ok(resp) = http.get(&list_url).send().await {
            if let Ok(targets) = resp.json::<Vec<Value>>().await {
                if let Some(page) = targets
                    .iter()
                    .find(|t| t["type"].as_str() == Some("page") && t["webSocketDebuggerUrl"].is_string())
                {
                    ws_debug_url = page["webSocketDebuggerUrl"].as_str().map(|s| s.to_string());
                    break;
                }
            }
        }
    }

    let debug_url = ws_debug_url.ok_or_else(|| {
        "游戏已启动，但 15 秒内未检测到 CDP 调试端口（该封包可能禁用了远程调试参数）".to_string()
    })?;

    let (ws_stream, _) = connect_async(&debug_url)
        .await
        .map_err(|e| format!("连接游戏 CDP 调试端口失败: {e}"))?;
    let (mut write, mut read) = ws_stream.split();

    let game_id = crate::engine_detector::compute_game_id(cwd);
    let rendered = bridge_js
        .replace("__TC_WS_PORT__", &ws_port.to_string())
        .replace("__TC_AUTH_TOKEN__", auth_token)
        .replace("__TC_GAME_ID__", &game_id);

    let eval_cmd = json!({
        "id": 1,
        "method": "Runtime.evaluate",
        "params": {
            "expression": rendered,
            "includeCommandLineAPI": false
        }
    });

    write
        .send(Message::Text(eval_cmd.to_string().into()))
        .await
        .map_err(|e| format!("发送 CDP 注入脚本失败: {e}"))?;

    let _ = tokio::time::timeout(Duration::from_secs(3), read.next()).await;
    Ok(format!("CDP_LAUNCHED: 已通过 CDP 端口 :{cdp_port} 将桥接脚本注入单文件游戏内存"))
}
