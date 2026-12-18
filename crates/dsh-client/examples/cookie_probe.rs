use dsh_client::DshGatewayClient;

#[tokio::main]
async fn main() {
    let base = std::env::var("DSH_URL").unwrap_or_else(|_| "http://127.0.0.1:3090".into());
    let c = DshGatewayClient::new(&base);
    c.bootstrap().await.expect("bootstrap");
    println!("cookie = [{}]", c.current_cookie());
    match c.session_list().await {
        Ok(v) => println!(
            "list ok, items={}",
            v.get("items")
                .and_then(|x| x.as_array())
                .map(|a| a.len())
                .unwrap_or(0)
        ),
        Err(e) => println!("list ERR: {e}"),
    }
}
