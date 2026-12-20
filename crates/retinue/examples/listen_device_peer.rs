#[path = "support/stock.rs"]
mod stock;

use std::time::Duration;

use retinue::destination::DestinationName;
use retinue::endpoint::{Endpoint, ListenAddr, ListenPolicy};
use retinue::identity::PrivateIdentity;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let device = std::env::args().nth(1).unwrap_or_else(|| "lo0".into());
    let ep = Endpoint::with_network_stamp_policy(
        PrivateIdentity::from_secret_bytes(&[0x1d; 64]),
        stock::stock_policy(),
    );
    let binds = [
        (
            "device",
            ListenAddr::Device {
                name: device,
                port: 0,
                prefer_ipv6: true,
            },
        ),
        (
            "host",
            ListenAddr::Host {
                name: "localhost".into(),
                port: 0,
                prefer_ipv6: false,
            },
        ),
    ];
    let mut listeners = Vec::new();
    for (label, addr) in binds {
        let listener = ep.listen_on(addr, ListenPolicy::default()).await?;
        println!("LISTENING {label} {}", listener.local_addr());
        listeners.push(listener);
    }
    let name = DestinationName::new("retinue", ["listen-device"]);
    ep.register(name.clone(), b"listen-device");
    println!("DEST {}", name.destination_hash(ep.identity()));
    loop {
        ep.announce(&name, b"listen-device");
        tokio::time::sleep(Duration::from_secs(3)).await;
    }
}
