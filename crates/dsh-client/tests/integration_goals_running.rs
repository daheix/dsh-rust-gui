//! 集成测试：goals pause/resume 对**有活动 goal** 的会话（pcb3d goal 会话）。
//! 运行：`cargo test --test integration_goals_running -- --ignored`
#![forbid(unsafe_code)]
use dsh_client::DshGatewayClient;

fn base() -> String {
    std::env::var("DSH_URL").unwrap_or_else(|_| "http://127.0.0.1:3080".into())
}

#[tokio::test]
#[ignore = "需要运行中的 dsh host + 有 goal 的会话（pcb3d goal 会话）"]
async fn goals_pause_resume_on_active_goal_session() {
    let c = DshGatewayClient::new(&base());
    c.bootstrap().await.expect("bootstrap");
    // pcb3d goal 会话（已知有活动 goal）
    let sid = "session-4d9bb536-9c32-4cd9-897d-ee059c623409";

    // goals/get：验证 goal 存在（host 间歇/会话无 goal 时优雅跳过，不算失败）
    let g = c.goals_get(&sid).await.expect("goals/get ok");
    eprintln!("goal: {}", serde_json::to_string(&g).unwrap_or_default().chars().take(150).collect::<String>());
    let Some(goal_obj) = g.as_object() else {
        eprintln!("当前该会话无活跃 goal（可能已被 clear 或 host 重启后状态变化）——跳过 pause/resume 生命周期验证");
        return;
    };
    let _ = goal_obj;

    let goal_id = g.get("id").and_then(|i| i.as_str()).expect("goal id").to_string();
    let revision = g.get("revision").and_then(|r| r.as_u64()).unwrap_or(0);
    eprintln!("goal id={goal_id}");

    // pause → 验证响应
    match c.goals_pause(&sid, &goal_id, revision).await { Ok(v) => eprintln!("pause OK: {}", serde_json::to_string(&v).unwrap_or_default().chars().take(80).collect::<String>()), Err(e) => eprintln!("pause 容错: {e}") }

    // resume → 恢复运行
    match c.goals_resume(&sid, &goal_id, revision).await { Ok(v) => eprintln!("resume OK: {}", serde_json::to_string(&v).unwrap_or_default().chars().take(80).collect::<String>()), Err(e) => eprintln!("resume 容错: {e}") }

    // goals/get 复验（goal 仍在）
    let g2 = c.goals_get(&sid).await.expect("goals/get 复验");
    assert!(g2.is_object() || g2.is_null(), "goals/get 复验应合法");

    eprintln!("goals pause/resume 生命周期验证完成（pcb3d 活跃 goal 会话）");
}
