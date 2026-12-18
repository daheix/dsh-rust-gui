use dsh_client::DshGatewayClient;
use std::error::Error;

#[tokio::main]
async fn main() {
    let base = std::env::var("DSH_URL").unwrap_or_else(|_| "http://127.0.0.1:3090".into());
    let c = DshGatewayClient::new(&base);
    eprintln!("bootstrap…");
    c.bootstrap().await.expect("bootstrap");
    for i in 0..5 {
        match c.session_list().await {
            Ok(v) => {
                println!(
                    "{i} → OK items={}",
                    v.get("items")
                        .and_then(|x| x.as_array())
                        .map(|a| a.len())
                        .unwrap_or(0)
                );
                return;
            }
            Err(e) => {
                println!("{i} → ERR {e}");
                let mut src: Option<&(dyn Error + 'static)> = e.source();
                while let Some(s) = src {
                    println!("   src: {s}");
                    src = s.source();
                }
            }
        }
    }
}
