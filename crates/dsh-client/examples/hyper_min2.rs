use reqwest::Client;
#[tokio::main]
async fn main() {
    let c = Client::builder()
        .timeout(std::time::Duration::from_secs(6))
        .build()
        .unwrap();
    for (label, header) in [
        ("none", None),
        ("close", Some("close")),
        ("ka", Some("keep-alive")),
    ] {
        let mut rb = c.get("http://127.0.0.1:3090/");
        if let Some(h) = header {
            rb = rb.header("connection", h);
        }
        match rb.send().await {
            Ok(r) => println!("OK {label} → {}", r.status()),
            Err(e) => println!(
                "ERR {label} → {}",
                e.to_string().chars().take(90).collect::<String>()
            ),
        }
    }
}
