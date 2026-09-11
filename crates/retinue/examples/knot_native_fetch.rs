use retinue::{endpoint::Endpoint, hash::AddressHash, identity::PrivateIdentity};
use std::time::Duration;
#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    tokio::time::timeout(Duration::from_secs(40), async {
        let dest = AddressHash::from_bytes(hex::decode("5bbaf38250b3f61469bb6c1f7ab693c1")?.try_into().unwrap());
        let ep = Endpoint::new(PrivateIdentity::from_secret_bytes(&[0x78; 64]));
        ep.attach_tcp_client("127.0.0.1:5699".parse()?).await?;
        ep.request_path(dest);
        let peer = loop {
            if let Some(peer) = ep.resolve(dest) { break peer; }
            ep.next_announcement().await?;
        };
        for path in [b"/page/notes.mu".as_slice(), b"/page/about.mu"] {
            let bytes = retinue::nomadnet::fetch_page(&ep, dest, peer, path).await?;
            use sha2::{Digest, Sha256};
            println!("{} LEN {} SHA256 {}", String::from_utf8_lossy(path), bytes.len(), hex::encode(Sha256::digest(&bytes)));
        }
        ep.close();
        Ok::<_, Box<dyn std::error::Error>>(())
    }).await?
}
