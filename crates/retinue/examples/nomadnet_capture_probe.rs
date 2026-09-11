//! Loopback capture probe for a stock Nomad Network request.
//!
//! This is deliberately a wire capture only. It registers the public
//! `nomadnetwork.node` aspect, prints its known destination/path hash, and
//! emits the complete decrypted request plaintext as hex. It does not parse
//! or interpret the Nomad Network application envelope.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use retinue::announce::{self, AnnounceBlob, TimebaseGenerator};
use retinue::destination::DestinationName;
use retinue::hash::AddressHash;
use retinue::identity::PrivateIdentity;
use retinue::iface::tcp::{RecvError, TcpInterface, TcpInterfaceListener};
use retinue::link::{self, Inbound, Link, LinkMode, LinkTrailer};
use retinue::packet::PacketType;
use retinue::request::{Request, Response};

const IDENTITY_SEED: [u8; 64] = [0x31; 64];
const EPHEMERAL_SEED: [u8; 64] = [0x73; 64];

fn announce_blob(generator: &mut TimebaseGenerator) -> AnnounceBlob {
    let seconds = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("system clock")
        .as_secs();
    let ordinal = generator.next(seconds).expect("announce timebase");
    AnnounceBlob::mint([0x31; 5], ordinal).expect("announce timebase fits")
}

async fn send(iface: &mut TcpInterface, packet: &retinue::packet::Packet) {
    iface.send(packet).await.expect("send packet")
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let listener = TcpInterfaceListener::bind("127.0.0.1:0".parse()?).await?;
    let identity = PrivateIdentity::from_secret_bytes(&IDENTITY_SEED);
    let name = DestinationName::new("nomadnetwork", ["node"]);
    let destination = name.destination_hash(identity.public());
    let path = b"/page/index.mu";
    println!("LISTENING {}", listener.local_addr()?.port());
    println!("DESTINATION {destination}");
    println!("NAME_HASH {}", name.name_hash());
    println!("REQUEST_PATH_HASH {}", AddressHash::of(path));
    println!("KNOWN_REQUEST_PATH {path:?}");

    let mut iface = tokio::time::timeout(Duration::from_secs(120), listener.accept()).await??;

    let mut timebase = TimebaseGenerator::host(0).expect("valid host timebase");
    send(
        &mut iface,
        &announce::build(
            &identity,
            name.name_hash(),
            &announce_blob(&mut timebase),
            None,
            b"nomadnetwork.node",
        ),
    )
    .await;

    let mut link: Option<Link> = None;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(120);
    while tokio::time::Instant::now() < deadline {
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        let packet = match tokio::time::timeout(remaining, iface.recv()).await {
            Err(_) => break,
            Ok(Err(RecvError::Wire(_))) => continue,
            Ok(Err(RecvError::Io(_))) => break,
            Ok(Ok(packet)) => packet,
        };
        match &link {
            None if packet.packet_type == PacketType::LinkRequest
                && packet.destination == destination =>
            {
                let (accepted, proof) = link::accept(
                    &packet,
                    &identity,
                    &EPHEMERAL_SEED,
                    LinkTrailer {
                        mode: LinkMode::Aes256Cbc,
                        mtu: 500,
                    },
                )?;
                println!("LINK_ACCEPTED {}", accepted.id());
                send(&mut iface, &proof).await;
                link = Some(accepted);
            }
            Some(current) => match current.receive(&packet) {
                Some(Inbound::Request(data)) => {
                    println!("REQUEST_PLAINTEXT {}", hex::encode(&data));
                    let request = Request::unpack(&data).expect("stock request envelope");
                    assert_eq!(request.path_hash, AddressHash::of(path));
                    let response_id = packet.hash();
                    let response = Response::new(response_id, b"Native Retinue page\n".to_vec());
                    send(
                        &mut iface,
                        &current.response_packet(&response.pack(), &[0x41; 16]),
                    )
                    .await;
                    println!("SENT_RESPONSE request_id={response_id}");
                    break;
                }
                Some(Inbound::Close) => {
                    println!("RECV_CLOSE");
                    break;
                }
                _ => {}
            },
            None => {}
        }
    }
    println!("DONE");
    Ok(())
}
