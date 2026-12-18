use reqwest::Client;
#[tokio::main]
async fn main() {
    let c = Client::builder()
        .timeout(std::time::Duration::from_secs(4))
        .build()
        .unwrap();
    match c.get("http://127.0.0.1:3090/").send().await {
        Ok(r) => println!("OK → {}", r.status()),
        Err(e) => println!(
            "ERR → {}",
            e.to_string().chars().take(100).collect::<String>()
        ),
    }
}
