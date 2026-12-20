#[path = "support/stock.rs"]
mod stock;

use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};

use retinue::destination::DestinationName;
use retinue::endpoint::Endpoint;
use retinue::identity::PrivateIdentity;

const IDENTITY_SEED: [u8; 64] = [0x11; 64];

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let identity = PrivateIdentity::from_secret_bytes(&IDENTITY_SEED);
    let endpoint = Endpoint::with_network_stamp_policy(identity, stock::stock_policy());
    let addr = endpoint.listen_tcp("127.0.0.1:0".parse()?).await?;
    println!("LISTENING {}", addr.port());
    tokio::time::sleep(Duration::from_millis(250)).await;

    let name = DestinationName::new("retinue", ["stream"]);
    endpoint.register(name.clone(), b"stream");
    for _ in 0..5 {
        endpoint.announce(&name, b"stream");
        tokio::time::sleep(Duration::from_millis(600)).await;
    }

    println!("WAITING_LINK");
    let mut link = endpoint.accept().await?;
    println!("LINK {}", link.link_id());

    let mut buf = [0u8; 1024];
    loop {
        match tokio::time::timeout(Duration::from_secs(20), link.read(&mut buf)).await {
            Err(_) => break,
            Ok(Ok(0)) => break,
            Ok(Ok(n)) => {
                println!("RECV {}", String::from_utf8_lossy(&buf[..n]));
                let mut reply = b"echo:".to_vec();
                reply.extend_from_slice(&buf[..n]);
                if link.write_all(&reply).await.is_err() {
                    break;
                }
                let _ = link.flush().await;
                println!("SENT_ECHO");
            }
            Ok(Err(_)) => break,
        }
    }

    println!("DONE");
    Ok(())
}
