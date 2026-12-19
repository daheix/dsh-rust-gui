// 对照诊断：session/follow（已知可用）vs workspace/follow（变体 payload）
use futures_util::{SinkExt, StreamExt};
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::Message;

#[tokio::main]
async fn main() {
    let base = std::env::var("DSH_URL").unwrap_or_else(|_| "http://127.0.0.1:3080".into());
    let ck = std::env::var("DSH_COOKIE").unwrap_or_default();
    let ws_url = format!("{}{}/api/remote.mux", base.replace("http://", "ws://"), "");
    let mut req = ws_url.into_client_request().expect("into request");
    if !ck.is_empty() {
        if let Ok(v) = ck.parse() {
            req.headers_mut().insert("cookie", v);
        }
    }
    let (mut ws, resp) = tokio_tungstenite::connect_async(req).await.expect("connect");
    eprintln!("connected, status={}", resp.status());
    let (mut tx, mut rx) = ws.split();

    let cases = [
        ("s-a", "session/follow", serde_json::json!({"args": {"request": {"address": {"kind": "session", "sessionId": "session-4d9bb536-9c32-4cd9-897d-ee059c623409"}, "assistantStream": false}}})),
        ("s-b", "workspace/follow", serde_json::json!({"args": {}})),
        ("s-c", "workspace/follow", serde_json::json!({})),
        ("s-d", "workspace/follow", serde_json::json!({"args": {"request": {}}})),
    ];
    for (sid, ep, payload) in cases {
        let open = serde_json::json!({"type": "open", "streamId": sid, "endpoint": ep, "payload": payload});
        tx.send(Message::Text(open.to_string())).await.expect("send");
        // 每个开 2 秒收帧
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
        let mut got = 0;
        while std::time::Instant::now() < deadline {
            match tokio::time::timeout(deadline - std::time::Instant::now(), rx.next()).await {
                Ok(Some(Ok(Message::Text(t)))) => {
                    got += 1;
                    if got <= 2 {
                        eprintln!("[{sid}/{ep}] 帧: {}", t.chars().take(180).collect::<String>());
                    }
                }
                Ok(Some(Ok(_))) => {}
                Ok(Some(Err(e))) => { eprintln!("[{sid}] ws err: {e}"); break; }
                Ok(None) => { eprintln!("[{sid}] 连接被服务端关闭"); return; }
                Err(_) => break, // 超时
            }
        }
        eprintln!("[{sid}/{ep}] 2s 收帧数: {got}");
    }
}
