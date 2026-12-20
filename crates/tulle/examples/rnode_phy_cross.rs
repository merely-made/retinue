use std::time::Duration;

use tulle::PhyProfile;
use tulle::airtime::AirtimeBudget;
use tulle::direct_phy_serial::{DirectPhySerialConfig, DirectPhySerialLink};
use tulle::lora::{CodingRate, LoRaParams};
use tulle::serial::{RNodeSerialLink, SerialPumpConfig};

const SYNC_WORD: u8 = 0x12;
const PREAMBLE_SYMBOLS: u16 = 16;

fn tagged(round: u32, len: usize, label: u8) -> Vec<u8> {
    let mut frame = vec![label; len];
    frame[..4].copy_from_slice(&round.to_be_bytes());
    frame
}

#[derive(Debug, PartialEq, Eq)]
enum Outcome {
    Heard,
    Silent,
    PumpGone,
}

fn difference(got: &[u8], wanted: &[u8]) -> String {
    if got.len() != wanted.len() {
        return format!(", length {} not {}", got.len(), wanted.len());
    }
    match got.iter().zip(wanted).position(|(a, b)| a != b) {
        Some(at) => {
            let differing: Vec<String> = got
                .iter()
                .zip(wanted)
                .enumerate()
                .filter(|(_, (a, b))| a != b)
                .map(|(index, (a, b))| format!("{index}:{a:02x}/{b:02x}"))
                .collect();
            format!(
                ", DAMAGED first at byte {at} ({} of {} bytes differ) [{}]",
                differing.len(),
                got.len(),
                differing.join(" "),
            )
        }
        None => String::new(),
    }
}

#[allow(async_fn_in_trait)]
trait Listen {
    async fn next_frame(&mut self) -> Option<Vec<u8>>;
}

impl Listen for RNodeSerialLink {
    async fn next_frame(&mut self) -> Option<Vec<u8>> {
        self.recv().await.map(|received| received.frame)
    }
}

impl Listen for DirectPhySerialLink {
    async fn next_frame(&mut self) -> Option<Vec<u8>> {
        self.recv().await.map(|received| received.frame)
    }
}

async fn await_frame<L: Listen>(link: &mut L, wanted: &[u8], direction: &str) -> Outcome {
    tokio::time::timeout(Duration::from_secs(12), async {
        loop {
            match link.next_frame().await {
                Some(frame) if frame == wanted => return Outcome::Heard,
                Some(frame) => println!(
                    "  ({direction}: ignoring a {}-byte frame, round {:?} fill 0x{:02x}{})",
                    frame.len(),
                    frame
                        .get(..4)
                        .map(|tag| u32::from_be_bytes(tag.try_into().unwrap())),
                    frame.get(8).copied().unwrap_or(0),
                    difference(&frame, wanted),
                ),
                None => return Outcome::PumpGone,
            }
        }
    })
    .await
    .unwrap_or(Outcome::Silent)
}

#[tokio::main(flavor = "multi_thread", worker_threads = 4)]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let rnode_port = args.next().unwrap_or_else(|| "COM10".into());
    let phy_port = args.next().unwrap_or_else(|| "COM6".into());
    let rounds: u32 = args.next().map(|v| v.parse()).transpose()?.unwrap_or(8);
    let len: usize = args.next().map(|v| v.parse()).transpose()?.unwrap_or(64);
    let frequency_hz: u32 = args
        .next()
        .map(|v| v.parse())
        .transpose()?
        .unwrap_or(915_000_000);
    let bandwidth_hz: u32 = args
        .next()
        .map(|v| v.parse())
        .transpose()?
        .unwrap_or(125_000);

    let rnode_params = LoRaParams {
        spreading_factor: 8,
        bandwidth_hz,
        coding_rate: CodingRate::Cr45,
        frequency_hz,
        tx_power_dbm: 7,
        preamble_syms: PREAMBLE_SYMBOLS,
        explicit_header: true,
        crc: true,
    };
    let phy_profile = PhyProfile {
        frequency_hz,
        bandwidth_hz,
        spreading_factor: 8,
        coding_rate_denominator: 5,
        preamble_symbols: PREAMBLE_SYMBOLS,
        sync_word: SYNC_WORD,
        explicit_header: true,
        crc: true,
        invert_iq: false,
        tx_power_dbm: 7,
    };

    println!("opening {rnode_port} as an RNode and {phy_port} as direct PHY");
    let mut rnode = RNodeSerialLink::open(
        &rnode_port,
        rnode_params,
        AirtimeBudget::new(60_000, 60_000),
        SerialPumpConfig::default(),
    )?;
    let mut phy = DirectPhySerialLink::open(
        &phy_port,
        phy_profile,
        AirtimeBudget::new(60_000, 60_000),
        DirectPhySerialConfig {
            online_timeout: Duration::from_secs(10),
            transmit_timeout: Duration::from_secs(10),
            ..DirectPhySerialConfig::default()
        },
    )?;
    let firmware = tokio::time::timeout(Duration::from_secs(25), rnode.wait_online()).await??;
    tokio::time::timeout(Duration::from_secs(20), phy.wait_online()).await??;
    println!("online: rnode firmware={firmware:?}, direct phy ready");
    println!(
        "profile: {} Hz, BW {} kHz, SF8, CR4/5, sync 0x{SYNC_WORD:02x}, preamble {PREAMBLE_SYMBOLS}, \
         {len}-byte frames, {rounds} rounds each way",
        frequency_hz,
        bandwidth_hz / 1000,
    );

    let (mut to_phy, mut to_rnode) = (0_u32, 0_u32);
    for round in 0..rounds {
        let outbound = tagged(round, len, 0xA5);
        rnode.send(outbound.clone()).await?;
        let forward = await_frame(&mut phy, &outbound, "rnode->phy").await;
        if forward == Outcome::Heard {
            to_phy += 1;
        }
        tokio::time::sleep(Duration::from_millis(300)).await;

        let inbound = tagged(round, len, 0x5A);
        phy.send(inbound.clone()).await?;
        let reverse = await_frame(&mut rnode, &inbound, "phy->rnode").await;
        if reverse == Outcome::Heard {
            to_rnode += 1;
        }
        println!(
            "round {round}: rnode->phy {to_phy}/{} ({forward:?}), phy->rnode {to_rnode}/{} ({reverse:?})",
            round + 1,
            round + 1,
        );
        tokio::time::sleep(Duration::from_millis(300)).await;
    }

    println!("\nrnode -> phy: {to_phy} of {rounds}");
    println!("phy -> rnode: {to_rnode} of {rounds}");
    rnode.shutdown().await?;
    phy.shutdown().await?;
    if to_phy == 0 || to_rnode == 0 {
        return Err("a direction never crossed".into());
    }
    Ok(())
}
