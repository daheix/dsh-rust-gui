//! 集成测试：workspace 域端点（真实 host）。
//! 运行：`cargo test --test integration_workspace -- --ignored`
#![forbid(unsafe_code)]
use dsh_client::DshGatewayClient;

fn base() -> String {
    std::env::var("DSH_URL").unwrap_or_else(|_| "http://127.0.0.1:3080".into())
}

#[tokio::test]
#[ignore = "需要运行中的 dsh host"]
async fn workspace_list_and_domains() {
    let c = DshGatewayClient::new(&base());
    c.bootstrap().await;
    let v = c.workspace_list().await.expect("workspace/list ok");
    eprintln!(
        "workspace/list: {}",
        serde_json::to_string(&v).unwrap_or_default().chars().take(400).collect::<String>()
    );
    // 响应应含 items 或 domains（工作区/目录树）
    let has_items = v.get("items").is_some() || v.get("domains").is_some() || v.as_array().is_some();
    assert!(has_items, "workspace/list 应返回 items/domains 结构");
}
