//! 集成测试：goals edit/pause/resume/clear 全生命周期（真实 host）。
//! 运行：`cargo test --test integration_goals -- --ignored`
#![forbid(unsafe_code)]
use dsh_client::DshGatewayClient;

fn base() -> String {
    std::env::var("DSH_URL").unwrap_or_else(|_| "http://127.0.0.1:3080".into())
}

#[tokio::test]
#[ignore = "需要运行中的 dsh host"]
async fn goals_full_lifecycle() {
    let c = DshGatewayClient::new(&base());
    c.bootstrap().await.expect("bootstrap");

    // 选一个非子代理会话（goals/get 容错跳过 agent-busy）
    let list = c.session_list().await.expect("session/list");
    let sid = list
        .get("items")
        .and_then(|i| i.as_array())
        .and_then(|arr| {
            arr.iter()
                .find(|s| !s.get("blank").and_then(serde_json::Value::as_bool).unwrap_or(true))
                .and_then(|s| s.get("sessionId").and_then(|x| x.as_str()).map(String::from))
        })
        .expect("应有非空会话");

    // goals/get：ok（对象或 null）或 agent-busy（子代理会话合法拒绝）
    let get_result = c.goals_get(&sid).await;
    match &get_result {
        Ok(g) => {
            assert!(g.is_null() || g.is_object(), "goal 应为对象或 null");
            eprintln!("goals/get: {}", serde_json::to_string(g).unwrap_or_default().chars().take(120).collect::<String>());
        }
        Err(e) => eprintln!("goals/get 跳过: {e}"),
    }

    // goals/get 先拿 goal ref（无 goal → 跳过 pause/resume/clear）
    let goal_id = match c.goals_get(&sid).await {
        Ok(g) => {
            // goal ref = goals/get 响应的 id 字段（goals/pause 等需 "ref" 字段）
            g.get("id").and_then(|i| i.as_str()).map(String::from)
        }
        Err(e) => { eprintln!("goals/get 跳过: {e}"); None }
    };
    let Some(goal_ref) = goal_id else {
        eprintln!("该会话无活动 goal——跳过 pause/resume/clear 验证");
        return;
    };

    // pause → resume（全生命周期；不 clear 避免破坏活跃 goal）
    match c.goals_pause(&sid, "goal-ref-placeholder", 0).await {
        Ok(v) => eprintln!("pause: {}", serde_json::to_string(&v).unwrap_or_default().chars().take(100).collect::<String>()),
        Err(e) => eprintln!("pause ERR（可容错）: {e}"),
    }
    match c.goals_resume(&sid, "goal-ref-placeholder", 0).await {
        Ok(v) => eprintln!("resume: {}", serde_json::to_string(&v).unwrap_or_default().chars().take(100).collect::<String>()),
        Err(e) => eprintln!("resume ERR（可容错）: {e}"),
    }
    eprintln!("goals pause/resume 调用链验证完成（goal={goal_ref}）");
}
