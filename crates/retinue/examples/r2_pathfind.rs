#[path = "support/stock.rs"]
mod stock;

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use retinue::address_book::AddressBook;
use retinue::announce::{Announce, AnnounceBlob, TimebaseGenerator};
use retinue::destination::DestinationName;
use retinue::identity::PrivateIdentity;
use retinue::iface::tcp::{RecvError, TcpInterface, TcpInterfaceListener};
use retinue::packet::{Packet, PacketType};
use retinue::path;

const OUR_SEED: [u8; 64] = [0x22; 64];
const TARGET_SEED: [u8; 64] = [0x44; 64];

fn next_blob(generator: &mut TimebaseGenerator, nonce: u8) -> AnnounceBlob {
    let seconds = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let ordinal = generator.next(seconds).expect("announce timebase");
    AnnounceBlob::mint([nonce; 5], ordinal).expect("announce timebase fits")
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let listener = TcpInterfaceListener::bind("127.0.0.1:0".parse()?).await?;
    println!("LISTENING {}", listener.local_addr()?.port());
    let mut iface: TcpInterface = listener.accept().await?;
    tokio::time::sleep(Duration::from_millis(250)).await;

    let our_id = PrivateIdentity::from_secret_bytes(&OUR_SEED);
    let our_name = DestinationName::new("retinue", ["r2"]);
    let mut timebase = TimebaseGenerator::host(0).expect("valid host timebase");

    let target_id = *PrivateIdentity::from_secret_bytes(&TARGET_SEED).public();
    let target_dest = DestinationName::new("retinue", ["target"]).destination_hash(&target_id);
    println!("TARGET {target_dest}");

    let mut book = AddressBook::new();

    let blob = next_blob(&mut timebase, 0);
    let ann = stock::build(&our_id, our_name.name_hash(), &blob, None, b"r2");
    iface.send(&ann).await?;
    println!(
        "ANNOUNCED_SELF {}",
        our_name.destination_hash(our_id.public())
    );

    iface
        .send(&path::path_request(target_dest, &[0x5A; 16]))
        .await?;
    println!("SENT_PATH_REQUEST for {target_dest}");

    let mut cadence = tokio::time::interval(Duration::from_secs(2));
    cadence.tick().await;
    let mut re_announced = false;

    let deadline = tokio::time::Instant::now() + Duration::from_secs(20);
    loop {
        if tokio::time::Instant::now() >= deadline {
            println!("TIMEOUT");
            break;
        }
        if book.knows(target_dest) && re_announced {
            break;
        }
        tokio::select! {
            _ = cadence.tick() => {
                let blob = next_blob(&mut timebase, 1);
                let a = stock::build(&our_id, our_name.name_hash(), &blob, None, b"r2");
                let _ = iface.send(&a).await;
                re_announced = true;
                println!("RE_ANNOUNCED");
            }
            recv = iface.recv() => {
                match recv {
                    Err(RecvError::Io(_)) => break,
                    Err(RecvError::Wire(_)) => continue,
                    Ok(p) if p.packet_type == PacketType::Announce => {
                        if let Ok(a) = Announce::decode(&p) {
                            let dest = a.destination;
                            let newly = !book.knows(target_dest);
                            book.ingest(&a);
                            println!("INGESTED {dest} (book size {})", book.len());
                            if newly && book.knows(target_dest) {
                                let peer = book.resolve(target_dest).unwrap();
                                println!("RESOLVED_TARGET identity={}", peer.identity.hash());
                            }
                        }
                    }
                    Ok(_) => {}
                }
            }
        }
    }

    println!("DONE resolved={}", book.knows(target_dest));
    Ok(())
}

const _: fn(&Packet) = |_p| {};
