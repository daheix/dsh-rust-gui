// 手动 mux open 帧测试（绕过 follow_session 封装，直接验证协议）
use futures_util::{SinkExt, StreamExt};
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::Message;

#[tokio::main]
async fn main() {
    let base = std::env::var("DSH_URL").unwrap_or_else(|_| "http://127.0.0.1:3080".into());
    let ck = std::env::var("DSH_COOKIE").unwrap_or_default();
    let ws_url = format!("{}{}/api/remote.mux", base.replace("http://", "ws://"), "");
    eprintln!("ws_url={ws_url}");
    let mut req = ws_url.into_client_request().expect("into request");
    if !ck.is_empty() {
        if let Ok(v) = ck.parse() {
            req.headers_mut().insert("cookie", v);
        }
    }
    let (mut ws, resp) = tokio_tungstenite::connect_async(req)
        .await
        .expect("connect");
    eprintln!("connected, status={}", resp.status());
    let (mut tx, mut rx) = ws.split();
    let open = serde_json::json!({
        "type": "open",
        "streamId": "s-manual",
        "endpoint": "session/follow",
        "payload": { "args": { "request": {
            "address": { "kind": "session", "sessionId": "session-4d9bb536-9c32-4cd9-897d-ee059c623409" },
            "assistantStream": true
        }}}
    });
    tx.send(Message::Text(serde_json::to_string(&open).unwrap()))
        .await
        .expect("send open");
    eprintln!("open 帧已发");
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    let mut n = 0;
    loop {
        if std::time::Instant::now() > deadline {
            break;
        }
        match tokio::time::timeout(std::time::Duration::from_secs(8), rx.next()).await {
            Ok(Some(Ok(Message::Text(t)))) => {
                n += 1;
                eprintln!("frame {n}: {}", &t[..t.len().min(200)]);
            }
            Ok(Some(Ok(Message::Ping(p)))) => {
                let _ = tx.send(Message::Pong(p)).await;
            }
            Ok(Some(Ok(_))) => {
                n += 1;
            }
            Ok(Some(Err(e))) => {
                eprintln!("ws item err: {e}");
                break;
            }
            Ok(None) => {
                eprintln!("stream end (closed)");
                break;
            }
            Err(_) => {
                eprintln!("timeout waiting frame");
                break;
            }
        }
    }
    eprintln!("总帧: {n}");
}
