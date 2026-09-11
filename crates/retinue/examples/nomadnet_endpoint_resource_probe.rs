//! Endpoint-level Nomad Network request/resource interoperability probe.
//!
//! The request is validated only through Retinue's documented outer request
//! envelope. The application response is deterministic opaque bytes.

use std::time::Duration;

use retinue::destination::DestinationName;
use retinue::endpoint::Endpoint;
use retinue::identity::PrivateIdentity;
use retinue::nomadnet::{StaticNode, INDEX_PATH};

const BODY_LEN: usize = 128 * 1024;

fn body() -> Vec<u8> {
    let mut body = Vec::with_capacity(BODY_LEN);
    let line = b"Native Retinue resource page\n";
    while body.len() + line.len() <= BODY_LEN {
        body.extend_from_slice(line);
    }
    body.resize(BODY_LEN, b'R');
    body
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let endpoint = Endpoint::new(PrivateIdentity::from_secret_bytes(&[0x42; 64]));
    let mut node = StaticNode::new();
    node.insert_page(INDEX_PATH, body())?;
    let addr = endpoint.listen_tcp("127.0.0.1:0".parse()?).await?;
    let name = DestinationName::new("nomadnetwork", ["node"]);
    let destination = name.destination_hash(endpoint.identity());
    node.register(&endpoint);
    println!("LISTENING {}", addr.port());
    println!("DESTINATION {destination}");
    println!("BODY_LEN {BODY_LEN}");

    let accepted = tokio::time::timeout(Duration::from_secs(60), async {
        loop {
            tokio::select! {
                accepted = endpoint.accept_resource() => break accepted,
                _ = tokio::time::sleep(Duration::from_millis(250)) => {
                    endpoint.announce(&name, b"nomadnetwork.node");
                }
            }
        }
    })
    .await??;
    let served = node.serve_accepted(&endpoint, accepted).await?;
    println!("REQUEST_PATH_HASH {}", served.path_hash);
    println!("RESPONSE_MODE {:?}", served.mode);
    endpoint.close();
    println!("DONE");
    Ok(())
}
