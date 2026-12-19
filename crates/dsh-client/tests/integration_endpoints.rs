//! 集成测试：workspace/skills/jobs/session fork/rename/search 端点（真实 host）。
//! 运行：`cargo test --test integration_endpoints -- --ignored`
#![forbid(unsafe_code)]
use dsh_client::DshGatewayClient;

fn base() -> String {
    std::env::var("DSH_URL").unwrap_or_else(|_| "http://127.0.0.1:3080".into())
}

#[tokio::test]
#[ignore = "需要运行中的 dsh host"]
async fn session_rename_and_search() {
    let c = DshGatewayClient::new(&base());
    c.bootstrap().await.expect("bootstrap");
    let created = c.session_create("/home/wsc/mydsh", "ptc").await.expect("create");
    let sid = created.get("sessionId").and_then(|x| x.as_str()).expect("sid").to_string();
    let renamed = c.session_rename(&sid, "rust-gui-test").await.expect("rename ok");
    eprintln!("rename: {}", serde_json::to_string(&renamed).unwrap_or_default().chars().take(100).collect::<String>());
    // session search 在该部署中可能禁用（session-query index openAt="never"）——容错
    match c.session_search("rust-gui-test").await {
        Ok(v) => eprintln!("search: {}", serde_json::to_string(&v).unwrap_or_default().chars().take(100).collect::<String>()),
        Err(e) => eprintln!("search 容错: {e}"),
    }
}

#[tokio::test]
#[ignore = "需要运行中的 dsh host"]
async fn workspace_list_sessions() {
    let c = DshGatewayClient::new(&base());
    c.bootstrap().await.expect("bootstrap");
    // workspace 读取走 mux workspace/follow（见 integration_workspace.rs）
}

#[tokio::test]
#[ignore = "需要运行中的 dsh host"]
async fn skills_and_jobs() {
    let c = DshGatewayClient::new(&base());
    c.bootstrap().await.expect("bootstrap");
    let _ = c.skills_list().await; // 404 也可接受
    let _ = c.job_list().await;    // 404 也可接受
}
