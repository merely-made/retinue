#[path = "support/stock.rs"]
mod stock;

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use retinue::announce::{Announce, AnnounceBlob, TimebaseGenerator};
use retinue::destination::DestinationName;
use retinue::identity::PrivateIdentity;
use retinue::iface::tcp::{RecvError, TcpInterfaceListener};
use retinue::packet::PacketType;

const RETINUE_SEED: [u8; 64] = [0x11; 64];

fn announce_blob(generator: &mut TimebaseGenerator) -> AnnounceBlob {
    let seconds = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock is after 1970")
        .as_secs();
    let ordinal = generator.next(seconds).expect("announce timebase");
    AnnounceBlob::mint([0x11; 5], ordinal).expect("announce timebase fits")
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let listener = TcpInterfaceListener::bind("127.0.0.1:0".parse()?).await?;
    let port = listener.local_addr()?.port();

    println!("LISTENING {port}");

    let mut iface = listener.accept().await?;
    tokio::time::sleep(Duration::from_millis(250)).await;
    println!("ACCEPTED {}", iface.peer_addr()?);

    let identity = PrivateIdentity::from_secret_bytes(&RETINUE_SEED);
    let name = DestinationName::new("retinue", ["interop"]);
    let mut timebase = TimebaseGenerator::host(0).expect("valid host timebase");
    let blob = announce_blob(&mut timebase);
    let packet = stock::build(
        &identity,
        name.name_hash(),
        &blob,
        None,
        b"hello-from-retinue",
    );
    let dest = name.destination_hash(identity.public());
    iface.send(&packet).await?;
    println!("SENT_ANNOUNCE {dest}");

    let deadline = tokio::time::Instant::now() + Duration::from_secs(15);
    loop {
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        if remaining.is_zero() {
            println!("TIMEOUT waiting for an announce from RNS");
            return Ok(());
        }

        match tokio::time::timeout(remaining, iface.recv()).await {
            Err(_) => {
                println!("TIMEOUT waiting for an announce from RNS");
                return Ok(());
            }
            Ok(Err(RecvError::Io(e))) => {
                println!("IO_ERROR {e}");
                return Ok(());
            }
            Ok(Err(RecvError::Wire(e))) => {
                println!("SKIPPED undecodable frame: {e}");
            }
            Ok(Ok(p)) => {
                if p.packet_type != PacketType::Announce {
                    println!("SKIPPED non-announce packet type {:?}", p.packet_type);
                    continue;
                }
                match Announce::decode(&p) {
                    Ok(a) => {
                        println!(
                            "RECV_ANNOUNCE {} ratchet={}",
                            a.destination,
                            a.ratchet.is_some()
                        );
                        println!("  identity  {}", a.identity.hash());
                        println!("  app_data  {:?}", String::from_utf8_lossy(&a.app_data));
                        println!("VALIDATED_RNS_ANNOUNCE");
                        tokio::time::sleep(Duration::from_secs(2)).await;
                        return Ok(());
                    }
                    Err(e) => {
                        println!("REJECTED_RNS_ANNOUNCE {e}");
                        return Ok(());
                    }
                }
            }
        }
    }
}
