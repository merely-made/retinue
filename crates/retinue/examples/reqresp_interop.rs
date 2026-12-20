#[path = "support/stock.rs"]
mod stock;

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use retinue::announce::{AnnounceBlob, TimebaseGenerator};
use retinue::destination::DestinationName;
use retinue::identity::PrivateIdentity;
use retinue::iface::tcp::{RecvError, TcpInterface, TcpInterfaceListener};
use retinue::link::{self, Inbound, LinkMode, LinkTrailer, PendingLink};
use retinue::packet::{Packet, PacketType};
use retinue::request::{Request, Response};

const DEST_SEED: [u8; 64] = [0x11; 64];
const EPHEMERAL_SEED: [u8; 64] = [0x33; 64];
const OUR_SEED: [u8; 64] = [0x55; 64];
const OUR_EPHEMERAL: [u8; 64] = [0x77; 64];

fn now() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs_f64()
}
fn iv(n: u8) -> [u8; 16] {
    let t = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos()
        .to_le_bytes();
    let mut v = [0u8; 16];
    v[..8].copy_from_slice(&t[..8]);
    v[15] = n;
    v
}
fn next_blob(generator: &mut TimebaseGenerator) -> AnnounceBlob {
    let seconds = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let ordinal = generator.next(seconds).expect("announce timebase");
    AnnounceBlob::mint([0x55; 5], ordinal).expect("announce timebase fits")
}
async fn send(iface: &mut TcpInterface, p: &Packet) {
    iface.send(p).await.expect("send");
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let listener = TcpInterfaceListener::bind("127.0.0.1:0".parse()?).await?;
    println!("LISTENING {}", listener.local_addr()?.port());
    let mut iface = listener.accept().await?;

    tokio::time::sleep(Duration::from_millis(750)).await;

    let our_id = PrivateIdentity::from_secret_bytes(&OUR_SEED);
    let our_name = DestinationName::new("retinue", ["svc"]);
    let our_dest = our_name.destination_hash(our_id.public());
    let mut timebase = TimebaseGenerator::host(0).expect("valid host timebase");
    let mut fresh_announce = || {
        let blob = next_blob(&mut timebase);
        stock::build(&our_id, our_name.name_hash(), &blob, None, b"svc")
    };

    let peer = *PrivateIdentity::from_secret_bytes(&DEST_SEED).public();
    let dest = DestinationName::new("retinue", ["reqresp"]).destination_hash(&peer);
    let (pending, request) = PendingLink::open(
        dest,
        peer,
        &stock::link_seed(dest, EPHEMERAL_SEED),
        LinkTrailer {
            mode: LinkMode::Aes256Cbc,
            mtu: 500,
        },
    );

    let mut resp_link: Option<retinue::link::Link> = None;
    let proof_deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    let mut established: Option<retinue::link::Link> = None;

    while established.is_none() && tokio::time::Instant::now() < proof_deadline {
        send(&mut iface, &fresh_announce()).await;
        send(&mut iface, &request).await;

        let attempt_until =
            (tokio::time::Instant::now() + Duration::from_millis(1000)).min(proof_deadline);
        while tokio::time::Instant::now() < attempt_until {
            let left = attempt_until.saturating_duration_since(tokio::time::Instant::now());
            match tokio::time::timeout(left, iface.recv()).await {
                Err(_) => break,
                Ok(Err(RecvError::Io(e))) => {
                    println!("PROOF_WAIT_IO {e}");
                    break;
                }
                Ok(Err(_)) => continue,
                Ok(Ok(p)) if p.packet_type == PacketType::Proof => {
                    established = Some(pending.prove(&p)?);
                    break;
                }
                Ok(Ok(p))
                    if resp_link.is_none()
                        && p.packet_type == PacketType::LinkRequest
                        && p.destination == our_dest =>
                {
                    let (l, proof) = link::accept(
                        &p,
                        &our_id,
                        &OUR_EPHEMERAL,
                        LinkTrailer {
                            mode: LinkMode::Aes256Cbc,
                            mtu: 500,
                        },
                    )?;
                    send(&mut iface, &proof).await;
                    resp_link = Some(l);
                }
                Ok(Ok(_)) => continue,
            }
        }
    }

    let Some(out_link) = established else {
        println!("TIMEOUT proof");
        return Ok(());
    };
    send(&mut iface, &out_link.rtt_packet(0.05, &iv(1))).await;
    tokio::time::sleep(Duration::from_millis(400)).await;

    let req = Request::new(b"/echo", b"ping-from-retinue".to_vec(), now());
    let req_pkt = out_link.request_packet(&req.pack(), &iv(2));
    let request_id = req_pkt.hash();
    send(&mut iface, &req_pkt).await;
    println!("SENT_REQUEST id={request_id}");

    let mut direction1_done = false;
    let mut direction2_done = false;

    let deadline = tokio::time::Instant::now() + Duration::from_secs(20);
    while tokio::time::Instant::now() < deadline && !(direction1_done && direction2_done) {
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        let slice = remaining.min(Duration::from_secs(1));
        let packet = match tokio::time::timeout(slice, iface.recv()).await {
            Err(_) => {
                if resp_link.is_none() {
                    send(&mut iface, &fresh_announce()).await;
                }
                continue;
            }
            Ok(Err(RecvError::Wire(_))) => continue,
            Ok(Err(RecvError::Io(_))) => break,
            Ok(Ok(p)) => p,
        };

        if let Some(Inbound::Response(bytes)) = out_link.receive(&packet) {
            match Response::unpack(&bytes) {
                Ok(resp) => {
                    let matched = resp.request_id == request_id;
                    println!(
                        "RECV_RESPONSE data={} id_match={}",
                        String::from_utf8_lossy(&resp.data),
                        matched,
                    );
                    direction1_done = true;
                }
                Err(e) => println!("RESPONSE_PARSE_FAILED {e}"),
            }
            continue;
        }

        match &resp_link {
            None if packet.packet_type == PacketType::LinkRequest
                && packet.destination == our_dest =>
            {
                let (l, proof) = link::accept(
                    &packet,
                    &our_id,
                    &OUR_EPHEMERAL,
                    LinkTrailer {
                        mode: LinkMode::Aes256Cbc,
                        mtu: 500,
                    },
                )?;
                send(&mut iface, &proof).await;
                resp_link = Some(l);
            }
            Some(l) => {
                if let Some(Inbound::Request(bytes)) = l.receive(&packet) {
                    let incoming = Request::unpack(&bytes)?;
                    let id = packet.hash();
                    let mut data = b"retinue-echo:".to_vec();
                    data.extend_from_slice(&incoming.data);
                    let response = Response::new(id, data);
                    send(&mut iface, &l.response_packet(&response.pack(), &iv(3))).await;
                    println!("ANSWERED_REQUEST");
                    direction2_done = true;
                }
            }
            None => {}
        }
    }

    println!("DONE d1={direction1_done} d2={direction2_done}");

    tokio::time::sleep(Duration::from_millis(250)).await;
    Ok(())
}
