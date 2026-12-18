use reqwest::Client;
#[tokio::main]
async fn main() {
    let c = Client::builder()
        .timeout(std::time::Duration::from_secs(6))
        .build()
        .unwrap();
    for url in [
        "http://127.0.0.1:3999/",
        "http://192.168.254.193:3080/",
        "http://127.0.0.1:3090/",
    ] {
        match c.get(url).send().await {
            Ok(r) => println!("OK {url} → {}", r.status()),
            Err(e) => println!("ERR {url} → {e}"),
        }
    }
}
