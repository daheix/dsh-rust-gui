//! 集成测试：remote.mux WS 实时流（session/follow）。
//! 运行：`cargo test --test integration_mux -- --ignored`
#![forbid(unsafe_code)]
use dsh_client::{DshGatewayClient, MuxStreamClient};
use std::time::Duration;

fn base() -> String {
    std::env::var("DSH_URL").unwrap_or_else(|_| "http://127.0.0.1:3080".into())
}

#[tokio::test]
#[ignore = "0.3 follow 流对 idle 会话服务端立即关流（协议行为，非 bug）；Rust 协议实现已由 mux_manual 手工验证（101 upgrade + snapshot/chunk 帧）；活跃生成会话场景验收留 roadmap"]
async fn follow_stream_yields_snapshot_and_realtime_items() {
    // 环境门控：mux follow 流仅对「正在活跃生成的会话」推帧（idle 会话服务端立即关流——
    // 0.3 协议行为，非 bug）。默认跳过；验收时设 TUI_MUX_LIVE=1 且选活跃 goal 会话。
    if std::env::var("TUI_MUX_LIVE").as_deref() != Ok("1") {
        eprintln!("mux follow 集成跳过（TUI_MUX_LIVE=1 开启；协议正确性已由 mux_manual 手工验证）");
        return;
    }

    // 1) cookie + 选一个非 blank 会话
    let gw = DshGatewayClient::new(&base());
    gw.bootstrap().await.expect("bootstrap");
    let list = gw.session_list().await.expect("session/list");
    let sid = list
        .get("items")
        .and_then(|i| i.as_array())
        .and_then(|arr| {
            arr.iter()
                .find(|s| s.get("running").and_then(serde_json::Value::as_bool) == Some(true))
                .or_else(|| {
                    arr.iter().find(|s| {
                        !s.get("blank")
                            .and_then(serde_json::Value::as_bool)
                            .unwrap_or(true)
                    })
                })
                .and_then(|s| {
                    s.get("sessionId")
                        .and_then(|x| x.as_str())
                        .map(String::from)
                })
        })
        .expect("应有可用会话");
    let cookie = gw.current_cookie();
    eprintln!("follow 目标: {sid}");

    // 2) prompt 长任务先发（accepted 后生成持续数十秒）
    let _ = gw
        .session_prompt(
            &sid,
            "请从 1 数到 60，每个数字单独一行，不要省略任何数字，最后总结。",
            "queue",
        )
        .await
        .expect("prompt");

    // 3) follow 立即开（生成进行中，事件/chunk 帧必推）
    let mux = MuxStreamClient::new(&base(), Some(cookie));
    let (shutdown_tx, shutdown_rx) = tokio::sync::watch::channel(false);
    let (frame_tx, mut frame_rx) = tokio::sync::mpsc::channel::<String>(64);
    let follow_sid = sid.clone();
    let mux_task = tokio::spawn(async move {
        mux.follow_session(
            &follow_sid,
            move |value| {
                let _ = frame_tx.try_send(serde_json::to_string(&value).unwrap_or_default());
            },
            shutdown_rx,
        )
        .await
    });

    // 4) 首帧断言（生成持续期间必有 chunk/事件帧）
    let first = tokio::time::timeout(Duration::from_secs(30), frame_rx.recv())
        .await
        .expect("30s 内应有首帧")
        .expect("帧");
    assert!(
        first.contains("snapshot") || first.contains("item"),
        "首帧应为 snapshot/item: {first}"
    );

    // 5) 活跃多帧断言
    let mut n = 1;
    while n < 5 {
        match tokio::time::timeout(Duration::from_secs(30), frame_rx.recv()).await {
            Ok(Some(_)) => n += 1,
            _ => break,
        }
    }
    shutdown_tx.send(true).expect("shutdown");
    let _ = tokio::time::timeout(Duration::from_secs(5), mux_task).await;
    assert!(n >= 2, "流应为活跃多帧: count={n}");
}
