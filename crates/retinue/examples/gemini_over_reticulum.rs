#[path = "support/stock.rs"]
mod stock;

use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};

use retinue::destination::DestinationName;
use retinue::endpoint::Endpoint;
use retinue::hash::AddressHash;
use retinue::identity::{Identity, PrivateIdentity};

async fn resolve_named(
    endpoint: &Endpoint,
    name: &DestinationName,
    deadline: tokio::time::Instant,
) -> Option<(AddressHash, Identity)> {
    while tokio::time::Instant::now() < deadline {
        if let Ok(Ok(announce)) =
            tokio::time::timeout(Duration::from_millis(400), endpoint.next_announcement()).await
            && name.destination_hash(&announce.identity) == announce.destination
        {
            return Some((announce.destination, announce.identity));
        }
    }
    None
}

const CAPSULE_BODY: &str = "\
# Hello from a Reticulum capsule

This gemtext crossed a Reticulum link. No IP address, no DNS, no TLS: the link is
already end-to-end encrypted, and the destination hash is the peer's identity.

=> gemini://capsule/about   About this capsule
* smolweb and Reticulum are the same ethics at two layers
";

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let server_id = PrivateIdentity::from_secret_bytes(&[0x2a; 64]);
    let server = Endpoint::with_network_stamp_policy(server_id.clone(), stock::stock_policy());
    let addr = server.listen_tcp("127.0.0.1:0".parse()?).await?;
    let name = DestinationName::new("gemini", ["capsule"]);
    let dest = name.destination_hash(server_id.public());
    server.register(name.clone(), b"capsule");
    println!("CAPSULE  gemini://capsule/   (named; resolves to {dest})\n");

    tokio::spawn(async move {
        loop {
            server.announce(&name, b"capsule");
            tokio::select! {
                accepted = server.accept() => {
                    if let Ok(mut link) = accepted {
                        tokio::spawn(async move {
                            let mut buf = [0u8; 1024];
                            let n = link.read(&mut buf).await.unwrap_or(0);
                            let request = String::from_utf8_lossy(&buf[..n]);
                            println!("[capsule] request: {}", request.trim_end());
                            let response = format!("20 text/gemini\r\n{CAPSULE_BODY}");
                            let _ = link.write_all(response.as_bytes()).await;
                            let _ = link.flush().await;
                            let _ = link.shutdown().await;
                        });
                    }
                }
                _ = tokio::time::sleep(Duration::from_millis(250)) => {}
            }
        }
    });

    let client = Endpoint::with_network_stamp_policy(
        PrivateIdentity::from_secret_bytes(&[0x18; 64]),
        stock::stock_policy(),
    );
    client.attach_tcp_client(addr).await?;

    let authority = "capsule";
    let name = DestinationName::new("gemini", [authority]);
    let deadline = tokio::time::Instant::now() + Duration::from_secs(8);
    let (dest, identity) = resolve_named(&client, &name, deadline)
        .await
        .ok_or("capsule not found by name")?;
    println!("[client] resolved gemini://{authority}/ -> {dest}");

    let mut link = client.open(dest, identity).await?;

    let url = format!("gemini://{authority}/");
    link.write_all(format!("{url}\r\n").as_bytes()).await?;
    link.flush().await?;

    let mut raw = Vec::new();
    tokio::time::timeout(Duration::from_secs(6), link.read_to_end(&mut raw)).await??;

    let text = String::from_utf8_lossy(&raw);
    let (status, body) = text.split_once("\r\n").unwrap_or((text.as_ref(), ""));
    println!("\n[client] fetched gemini://{authority}/");
    println!("[client] status line: {status}");
    println!("[client] gemtext body:\n{body}");
    println!("(in mere: these bytes -> errand::gemini::parse -> nematic gemtext render)");

    Ok(())
}
