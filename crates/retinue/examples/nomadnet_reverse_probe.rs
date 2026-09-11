//! Reverse interop probe: Retinue requests pages from a stock Nomad Network node.

use std::time::Duration;

use retinue::endpoint::Endpoint;
use retinue::hash::AddressHash;
use retinue::identity::PrivateIdentity;
use retinue::request::Request;

const STOCK_DESTINATION: &str = "7fc8950ec4e50695be76eddc8e539ee8";

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let destination = AddressHash::from_bytes(
        hex::decode(STOCK_DESTINATION)
            .expect("stock destination hex")
            .try_into()
            .expect("16-byte destination"),
    );
    let endpoint = Endpoint::new(PrivateIdentity::from_secret_bytes(&[0x55; 64]));
    endpoint
        .attach_tcp_client("127.0.0.1:42429".parse()?)
        .await?;
    println!("PATH_REQUEST_QUEUED {}", endpoint.request_path(destination));
    let deadline = tokio::time::Instant::now() + Duration::from_secs(20);
    let peer = loop {
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        if remaining.is_zero() {
            return Err("stock node announce not received".into());
        }
        let announcement = tokio::time::timeout(remaining, endpoint.next_announcement()).await??;
        println!(
            "ANNOUNCE {} {}",
            announcement.destination,
            String::from_utf8_lossy(&announcement.app_data)
        );
        if announcement.destination == destination {
            break announcement.identity;
        }
    };
    for path in [b"/page/index.mu".as_slice(), b"/page/large.mu"] {
        let request = Request::new(path, Vec::new(), 0.0);
        let response = endpoint.request(destination, peer, &request).await?;
        println!(
            "PATH {} LEN {} SHA256 {}",
            String::from_utf8_lossy(path),
            response.data.len(),
            hex::encode(sha256(&response.data))
        );
        println!(
            "HEAD {}",
            hex::encode(&response.data[..response.data.len().min(32)])
        );
    }
    endpoint.close();
    Ok(())
}

fn sha256(data: &[u8]) -> [u8; 32] {
    use sha2::{Digest, Sha256};
    Sha256::digest(data).into()
}
