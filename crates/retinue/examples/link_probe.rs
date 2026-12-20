#[path = "support/stock.rs"]
mod stock;

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use retinue::announce::{AnnounceBlob, TimebaseGenerator};
use retinue::destination::DestinationName;
use retinue::hash::{AddressHash, NameHash, full_hash};
use retinue::identity::PrivateIdentity;
use retinue::iface::tcp::{RecvError, TcpInterfaceListener};
use retinue::packet::{DestinationType, HeaderType, Packet, PacketType, Propagation};

const RETINUE_SEED: [u8; 64] = [0x11; 64];
const EPHEMERAL_SEED: [u8; 64] = [0x22; 64];

const ORACLE_DEST: &str = "a8725a7e212dace39e9f99a8ac5da28c";

fn announce_blob(generator: &mut TimebaseGenerator) -> AnnounceBlob {
    let seconds = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock is after 1970")
        .as_secs();
    let ordinal = generator.next(seconds).expect("announce timebase");
    AnnounceBlob::mint([0x11; 5], ordinal).expect("announce timebase fits")
}

fn parse_hash(hex: &str) -> AddressHash {
    let mut b = [0u8; 16];
    hex::decode_to_slice(hex, &mut b).expect("valid hex");
    AddressHash::from_bytes(b)
}

fn link_id_candidates(request_payload: &[u8]) -> (AddressHash, AddressHash) {
    let over_all = AddressHash::of(request_payload);
    let over_keys = AddressHash::of(&request_payload[..request_payload.len().min(64)]);
    (over_all, over_keys)
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let listener = TcpInterfaceListener::bind("127.0.0.1:0".parse()?).await?;
    println!("LISTENING {}", listener.local_addr()?.port());

    let mut iface = listener.accept().await?;
    println!("ACCEPTED");

    let identity = PrivateIdentity::from_secret_bytes(&RETINUE_SEED);
    let name = DestinationName::new("retinue", ["interop"]);
    let our_dest = name.destination_hash(identity.public());
    let mut timebase = TimebaseGenerator::host(0).expect("valid host timebase");

    let ann = stock::build(
        &identity,
        name.name_hash(),
        &announce_blob(&mut timebase),
        None,
        b"link-probe",
    );
    iface.send(&ann).await?;
    println!("SENT_ANNOUNCE {our_dest}");

    let ephemeral = PrivateIdentity::from_secret_bytes(&EPHEMERAL_SEED);
    let request_payload = ephemeral.public().to_public_bytes().to_vec();
    let oracle_dest = parse_hash(ORACLE_DEST);

    let request = Packet {
        ifac: false,
        header_type: HeaderType::Type1,
        context_flag: false,
        propagation: Propagation::Broadcast,
        destination_type: DestinationType::Single,
        packet_type: PacketType::LinkRequest,
        hops: 0,
        transport: None,
        destination: oracle_dest,
        context: 0,
        payload: request_payload.clone(),
    };

    let (id_over_all, id_over_keys) = link_id_candidates(&request_payload);
    println!("SENT_LINKREQUEST payload={} bytes", request_payload.len());
    println!("  payload    {}", hex::encode(&request_payload));
    println!("  link_id? over-all-data  {id_over_all}");
    println!("  link_id? over-first-64  {id_over_keys}");
    println!(
        "  full_hash(payload)      {}",
        hex::encode(full_hash(&request_payload))
    );

    tokio::time::sleep(Duration::from_millis(300)).await;
    iface.send(&request).await?;

    let deadline = tokio::time::Instant::now() + Duration::from_secs(12);
    loop {
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        if remaining.is_zero() {
            println!("DONE");
            return Ok(());
        }
        match tokio::time::timeout(remaining, iface.recv()).await {
            Err(_) => {
                println!("DONE");
                return Ok(());
            }
            Ok(Err(RecvError::Io(e))) => {
                println!("IO_ERROR {e}");
                return Ok(());
            }
            Ok(Err(RecvError::Wire(e))) => {
                println!("UNDECODABLE {e}");
            }
            Ok(Ok(p)) => {
                println!(
                    "PACKET type={:?} dest_type={:?} ctx_flag={} context=0x{:02x} \
                     dest={} payload={} bytes",
                    p.packet_type,
                    p.destination_type,
                    u8::from(p.context_flag),
                    p.context,
                    p.destination,
                    p.payload.len(),
                );
                println!("  payload {}", hex::encode(&p.payload));

                match p.packet_type {
                    PacketType::LinkRequest => {
                        let (all, keys) = link_id_candidates(&p.payload);
                        println!("  >> RNS LINK REQUEST to {}", p.destination);
                        println!(
                            "     payload is {} bytes ({})",
                            p.payload.len(),
                            if p.payload.len() == 64 {
                                "keys only, NO trailer"
                            } else {
                                "LONGER than 64: there IS a trailer"
                            }
                        );
                        if p.payload.len() > 64 {
                            println!("     trailer  {}", hex::encode(&p.payload[64..]));
                        }
                        println!("     link_id if over all data : {all}");
                        println!("     link_id if over first 64 : {keys}");
                        println!("     (watch which one RNS addresses its next packet to)");
                    }
                    PacketType::Proof => {
                        println!("  >> RNS PROOF, addressed to {}", p.destination);
                        println!(
                            "     our link_id over-all-data : {id_over_all}  match={}",
                            p.destination == id_over_all
                        );
                        println!(
                            "     our link_id over-first-64 : {id_over_keys}  match={}",
                            p.destination == id_over_keys
                        );
                        println!(
                            "     proof payload is {} bytes ({})",
                            p.payload.len(),
                            match p.payload.len() {
                                96 => "sig(64) + pubkey(32), NO trailer",
                                99 => "sig(64) + pubkey(32) + 3-byte trailer",
                                n if n > 96 => "longer than 96: trailer present",
                                _ => "unexpected",
                            }
                        );
                        if p.payload.len() > 96 {
                            println!("     trailer  {}", hex::encode(&p.payload[96..]));
                        }
                        println!("     first32  {}", hex::encode(&p.payload[..32]));
                        println!(
                            "     last32   {}",
                            hex::encode(
                                &p.payload[p.payload.len().min(96) - 32..96.min(p.payload.len())]
                            )
                        );
                    }
                    _ => {}
                }
            }
        }
    }
}

const _: fn() = || {
    let _ = NameHash::of(b"");
};
