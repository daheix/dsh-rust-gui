//! 集成测试：session ops（prompt/cancel/events_page）真实 host。
//! 运行：`cargo test --test integration_session_ops -- --ignored`
#![forbid(unsafe_code)]
use dsh_client::DshGatewayClient;

fn base() -> String {
    std::env::var("DSH_URL").unwrap_or_else(|_| "http://127.0.0.1:3080".into())
}

#[tokio::test]
#[ignore = "需要运行中的 dsh host"]
async fn prompt_events_cancel_lifecycle() {
    let c = DshGatewayClient::new(&base());
    c.bootstrap().await.expect("bootstrap");
    let created = c
        .session_create("/home/wsc/mydsh", "ptc")
        .await
        .expect("create");
    let sid = created
        .get("sessionId")
        .and_then(|x| x.as_str())
        .expect("sid")
        .to_string();

    // prompt：真实发送（模型处理）
    let ack = c
        .session_prompt(&sid, "reply with exactly: PONG", "queue")
        .await
        .expect("prompt ok");
    assert_eq!(
        ack.get("accepted").and_then(|a| a.as_bool()),
        Some(true),
        "应 accepted"
    );

    // events 页：应有记录（至少 permission/sandbox 初始化事件）
    let page = c.session_events_page(&sid, 20).await.expect("events page");
    let records = page
        .get("records")
        .and_then(|r| r.as_array())
        .expect("records");
    assert!(!records.is_empty(), "应有事件记录");

    // cancel：应 ok（无论回合是否进行中）
    let cancel = c.session_cancel(&sid).await.expect("cancel ok");
    // 0.3 wire 实测：cancel 返回 {accepted:true}（无回合也可能 accepted）
    let accepted = cancel
        .get("accepted")
        .and_then(|a| a.as_bool())
        .or_else(|| cancel.get("ok").and_then(|o| o.as_bool()));
    assert_eq!(accepted, Some(true), "cancel 应 accepted");
}
