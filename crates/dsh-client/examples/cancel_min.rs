use dsh_client::DshGatewayClient;

#[tokio::main]
async fn main() {
    let base = std::env::var("DSH_URL").unwrap_or_else(|_| "http://127.0.0.1:3090".into());
    let c = DshGatewayClient::new(&base);
    c.bootstrap().await.expect("bootstrap");
    let created = c
        .session_create("/home/wsc/mydsh", "ptc")
        .await
        .expect("create");
    let sid = created
        .get("sessionId")
        .and_then(|s| s.as_str())
        .expect("sid")
        .to_string();
    println!("sid={sid}");
    let ack = c
        .session_prompt(&sid, "reply PONG", "queue")
        .await
        .expect("prompt");
    println!("prompt");
    println!("{}", serde_json::to_string(&ack).unwrap_or_default());
    let cancel = c.session_cancel(&sid).await;
    match cancel {
        Ok(v) => println!("cancel OK:",),
        Err(e) => println!("cancel ERR: {e}"),
    }
}
