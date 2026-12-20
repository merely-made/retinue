#[path = "../support/stock.rs"]
mod stock;

mod liveness;
mod resource;
mod segments;
mod stream;
mod support;
mod tap;

use std::sync::Arc;
use std::time::Duration;

use retinue::endpoint::Endpoint;
use retinue::identity::PrivateIdentity;
use tokio::net::TcpListener;

use liveness::liveness;
use resource::{resource_cancel, resource_meta, resource_recv, resource_send};
use segments::{request_resource, resource_segments};
use stream::{stream_open, stream_respond};
use tap::{Tally, print_tally, tap};

const IDENTITY_SEED: [u8; 64] = [0x47; 64];
const RNS_SINK_SEED: [u8; 64] = [0x5a; 64];
const RNS_STREAM_SEED: [u8; 64] = [0x5b; 64];
const RNS_LIVENESS_SEED: [u8; 64] = [0x5c; 64];
const RNS_BIG_REQUEST_SEED: [u8; 64] = [0x5d; 64];
const LINK_MDU: usize = 431;

fn payload(len: usize, seed: u32) -> Vec<u8> {
    let mut x = seed.max(1);
    (0..len)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            x as u8
        })
        .collect()
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [mode, len, seed] = args.as_slice() else {
        return Err("usage: library_oracle MODE LEN SEED".into());
    };
    let data = payload(len.parse()?, seed.parse()?);

    let endpoint = Arc::new(Endpoint::with_network_stamp_policy(
        PrivateIdentity::from_secret_bytes(&IDENTITY_SEED),
        stock::stock_policy(),
    ));
    let inner = endpoint.listen_tcp("127.0.0.1:0".parse()?).await?;
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    println!("LISTENING {}", listener.local_addr()?.port());
    let tally: Tally = Arc::default();
    tap(
        listener,
        inner,
        tally.clone(),
        mode == "resource-recv-drop-proof",
    )
    .await?;
    tokio::time::sleep(Duration::from_millis(250)).await;

    let run = match mode.as_str() {
        "resource-recv" | "resource-recv-drop-proof" => {
            resource_recv(Arc::clone(&endpoint), data).await
        }
        "resource-meta" => resource_meta(Arc::clone(&endpoint), data).await,
        "resource-cancel" => resource_cancel(Arc::clone(&endpoint), data).await,
        "resource-send" => resource_send(Arc::clone(&endpoint), data).await,
        "resource-segments" => resource_segments(Arc::clone(&endpoint), data).await,
        "request-resource" => request_resource(Arc::clone(&endpoint), data).await,
        "stream-respond" => stream_respond(Arc::clone(&endpoint), data).await,
        "stream-open" => stream_open(Arc::clone(&endpoint), data).await,
        "liveness" => {
            let hold = Duration::from_secs(len.parse()?);
            liveness(
                Arc::clone(&endpoint),
                hold,
                payload(LINK_MDU, seed.parse()?),
            )
            .await
        }
        other => Err(format!("unknown mode {other}")),
    };
    if let Err(error) = &run {
        println!("MODE_ERR {error}");
    }
    let _ = tokio::time::timeout(
        Duration::from_secs(10),
        endpoint.shutdown(Duration::from_secs(3)),
    )
    .await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    print_tally(&tally);
    println!("DONE");
    run.map_err(Into::into)
}
