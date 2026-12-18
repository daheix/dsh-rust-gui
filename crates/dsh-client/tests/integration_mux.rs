//! 集成测试：remote.mux WS 实时流（session/follow）。
//! 运行：`cargo test --test integration_mux -- --ignored`
#![forbid(unsafe_code)]
use dsh_client::{DshGatewayClient, MuxStreamClient};
use std::time::Duration;

fn base() -> String {
    std::env::var("DSH_URL").unwrap_or_else(|_| "http://127.0.0.1:3080".into())
}

#[tokio::test]
#[ignore = "需要运行中的 dsh host（验收阶段跑）"]
async fn follow_stream_yields_snapshot_and_realtime_items() {
    // 1) 建明文会话 + cookie（HTTP 客户端 bootstrap）
    let gw = DshGatewayClient::new(&base());
    gw.bootstrap().await.expect("bootstrap");
    let created = gw.session_create("/home/wsc/mydsh", "ptc").await.expect("create");
    let sid = created.get("sessionId").and_then(|x| x.as_str()).expect("sid").to_string();

    // 2) 会话 Cookie：直连 host 场景由客户端 bootstrap 自领；经 dsh-tui-proxy 时代理托管
    //    （上游 200 直放行，无 set-cookie）——两种情况都合法，mux 空 cookie 经代理 upgrade 隧道注入。
    let cookie = gw.current_cookie();
    eprintln!("cookie={cookie}");

    // 3) 经 mux 开 follow 流，收帧
    let mux = MuxStreamClient::new(&base(), Some(cookie));
    let (shutdown_tx, shutdown_rx) = tokio::sync::watch::channel(false);
    let (frame_tx, mut frame_rx) = tokio::sync::mpsc::channel::<String>(64);
    let follow_sid = sid.clone();
    let mux_task = tokio::spawn(async move {
        mux.follow_session(&follow_sid, move |value| {
            let _ = frame_tx.try_send(serde_json::to_string(&value).unwrap_or_default());
        }, shutdown_rx).await
    });

    // 4) 断言：首帧 snapshot；blank 会话可能静默 → 先 prompt 触发一次活动
    let gw2 = DshGatewayClient::new(&base());
    gw2.bootstrap().await.expect("bootstrap2");
    let mut first = tokio::time::timeout(Duration::from_secs(15), frame_rx.recv()).await;
    if first.is_err() {
        let _ = gw2.session_prompt(&sid, "ping", "queue").await;
        first = tokio::time::timeout(Duration::from_secs(15), frame_rx.recv()).await;
    }
    let first = first.expect("30s 内应有首帧").expect("帧");
    assert!(first.contains("snapshot") || first.contains("item"), "首帧应为 snapshot/item: {first}");

    // 5) 收多帧验证流活跃（snapshot + 事件/assistant-stream）
    let mut kinds = vec![];
    while kinds.len() < 5 {
        match tokio::time::timeout(Duration::from_secs(20), frame_rx.recv()).await {
            Ok(Some(f)) => kinds.push(f),
            _ => break,
        }
    }
    let n = kinds.len();
    shutdown_tx.send(true).expect("shutdown");
    let _ = tokio::time::timeout(Duration::from_secs(5), mux_task).await;
    assert!(n >= 2, "流应为活跃多帧: count={n}");
}