//! 集成测试：workspace/follow mux baseline（真实 host，只读）。
//! 0.3 无 workspace/list——workspace 树通过 mux 流 workspace/follow 的 baseline 帧获取。
//! 运行：`cargo test --test integration_workspace -- --ignored`
#![forbid(unsafe_code)]
use dsh_client::{DshGatewayClient, MuxStreamClient};

fn base() -> String {
    std::env::var("DSH_URL").unwrap_or_else(|_| "http://127.0.0.1:3080".into())
}

#[tokio::test]
#[ignore = "需要运行中的 dsh host（只读）"]
async fn workspace_follow_baseline() {
    let c = DshGatewayClient::new(&base());
    c.bootstrap().await.expect("bootstrap");
    let cookie = c.cookie_header();
    let m = MuxStreamClient::new(&base(), cookie);
    let (shutdown_tx, shutdown_rx) = tokio::sync::watch::channel(false);
    let got = std::sync::Arc::new(tokio::sync::Mutex::new(None::<serde_json::Value>));
    let got2 = got.clone();
    let handle = tokio::spawn(async move {
        let r = m
            .workspace_follow_baseline(move |v| {
                if let Ok(mut g) = got2.try_lock() {
                    if g.is_none() {
                        *g = Some(v);
                    }
                }
            }, shutdown_rx)
            .await;
        eprintln!("follow result: {:?}", r.as_ref().map(|_| "ok").map_err(|e| e.to_string()));
    });
    tokio::time::sleep(std::time::Duration::from_secs(5)).await;
    shutdown_tx.send_replace(true);
    let _ = handle.await;
    let g = got.lock().await.clone();
    eprintln!("baseline: {}", serde_json::to_string(&g).unwrap_or_default().chars().take(400).collect::<String>());
    let v = g.expect("应收到 workspace baseline 帧");
    let items = v.pointer("/value/items").and_then(serde_json::Value::as_array);
    assert!(items.is_some(), "baseline 应含 value.items");
}
