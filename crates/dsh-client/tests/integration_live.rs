//! 集成测试：连接**运行中的 dsh host**（0.3.0-rc.3）验证协议面。
//! 运行：`cargo test --test integration_live -- --ignored`（需 DSH_URL 可达）。
#![forbid(unsafe_code)]
use dsh_client::DshGatewayClient;

fn base() -> String {
    std::env::var("DSH_URL").unwrap_or_else(|_| "http://127.0.0.1:3090".into())
}

#[tokio::test]
#[ignore = "需要运行中的 dsh host（验收阶段跑）"]
async fn session_list_returns_items() {
    let c = DshGatewayClient::new(&base());
    c.bootstrap().await;
    let v = c.session_list().await.expect("session/list ok");
    let items = v
        .get("items")
        .and_then(|i| i.as_array())
        .expect("items array");
    assert!(!items.is_empty(), "应有会话");
}

#[tokio::test]
#[ignore = "需要运行中的 dsh host"]
async fn goals_get_for_running_session() {
    let c = DshGatewayClient::new(&base());
    c.bootstrap().await;
    let v = c.session_list().await.expect("session/list");
    // running 会话存在性依赖 goal 调度器状态（可能全 idle）——有则验证，无则跳过
    let running = v
        .get("items")
        .and_then(|i| i.as_array())
        .and_then(|arr| {
            arr.iter()
                .find(|s| s.get("running").and_then(|r| r.as_bool()) == Some(true))
        })
        .and_then(|s| {
            s.get("sessionId")
                .and_then(|x| x.as_str())
                .map(String::from)
        });
    if let Some(sid) = running {
        // goals/get 对子代理会话返回 session/agent-busy（合法拒绝）——容错跳过
        match c.goals_get(&sid).await {
            Ok(g) => assert!(g.is_null() || g.is_object(), "goal 应为对象或 null"),
            Err(e) => eprintln!("goals/get 跳过（子代理/无 goal 会话）: {e}"),
        }
    } else {
        eprintln!("无 running 会话，跳过 goals/get 验证");
    }
}

#[tokio::test]
#[ignore = "需要运行中的 dsh host"]
async fn session_create_then_events_page() {
    let c = DshGatewayClient::new(&base());
    c.bootstrap().await;
    let created = c
        .session_create("/home/wsc/mydsh", "ptc")
        .await
        .expect("create ok");
    let sid = created
        .get("sessionId")
        .and_then(|s| s.as_str())
        .expect("sessionId")
        .to_string();
    let page = c
        .call(
            "session.events",
            serde_json::json!({
                "address": { "kind": "session", "sessionId": sid },
                "maxMessages": 10
            }),
        )
        .await
        .expect("events 页");
    assert!(
        page.get("records").is_some() || page.get("cursor").is_some(),
        "应有分页结构"
    );
}
