use dsh_client::{DshGatewayClient, MuxStreamClient};

#[tokio::main]
async fn main() {
    let base = std::env::var("DSH_URL").unwrap_or_else(|_| "http://127.0.0.1:3080".into());
    let gw = DshGatewayClient::new(&base);
    gw.bootstrap().await.expect("bootstrap");
    let cookie = gw.current_cookie();
    eprintln!("cookie len={}", cookie.len());
    // 用已知有内容的 pcb3d goal 会话（blank 新会话 follow 立即 Close 无帧）
    let sid = "session-4d9bb536-9c32-4cd9-897d-ee059c623409".to_string();
    eprintln!("sid={sid}");

    // 先 prompt 触发生成
    let ack = gw
        .session_prompt(&sid, "count from 1 to 10 slowly", "queue")
        .await
        .expect("prompt");
    eprintln!(
        "prompt ack: {}",
        serde_json::to_string(&ack).unwrap_or_default()
    );

    // follow 流
    let mux = MuxStreamClient::new(&base, Some(cookie));
    let (shutdown_tx, shutdown_rx) = tokio::sync::watch::channel(false);
    let (frame_tx, mut frame_rx) = tokio::sync::mpsc::channel::<String>(128);
    let follow_sid = sid.clone();
    let mux_task = tokio::spawn(async move {
        if let Err(e) = mux
            .follow_session(
                &follow_sid,
                move |value| {
                    let _ = frame_tx.try_send(serde_json::to_string(&value).unwrap_or_default());
                },
                shutdown_rx,
            )
            .await
        {
            eprintln!("mux task ERR: {e}");
        }
    });

    // 收帧 30 秒
    let mut n = 0;
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    loop {
        if std::time::Instant::now() > deadline {
            break;
        }
        match tokio::time::timeout(std::time::Duration::from_secs(5), frame_rx.recv()).await {
            Ok(Some(f)) => {
                n += 1;
                if n <= 5 {
                    eprintln!("frame {n}: {f}");
                }
            }
            Ok(None) => break,
            Err(_) => continue,
        }
    }
    eprintln!("总帧数: {n}");
    shutdown_tx.send(true).ok();
    let _ = mux_task.await;
}
