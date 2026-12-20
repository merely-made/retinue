#[path = "support/stock.rs"]
mod stock;

use core::future::Future;
use std::time::Duration;

use retinue::destination::DestinationName;
use retinue::endpoint::Endpoint;
use retinue::identity::PrivateIdentity;
use retinue::iface::tulle::drive;
use tulle::PhyProfile;
use tulle::airtime::AirtimeBudget;
use tulle::direct_phy_serial::{DirectPhySerialConfig, DirectPhySerialLink};
use tulle::radio_io::PacketRadio;

struct LoggedRadio(DirectPhySerialLink);

#[allow(clippy::manual_async_fn)]
impl PacketRadio for LoggedRadio {
    fn max_frame_len(&self) -> usize {
        self.0.max_frame_len()
    }

    fn send_frame(
        &self,
        frame: Vec<u8>,
    ) -> impl Future<Output = Result<Duration, tulle::serial::TransmitError>> + Send {
        async move {
            let head = hex::encode(&frame[..frame.len().min(20)]);
            let result = self.0.send_frame(frame).await;
            match &result {
                Ok(air) => println!("  tx ok {}ms {head}..", air.as_millis()),
                Err(e) => println!("  tx FAILED {e:?} {head}.."),
            }
            result
        }
    }

    fn recv_frame(&mut self) -> impl Future<Output = Option<tulle::link::Received>> + Send {
        async move {
            let received = self.0.recv_frame().await;
            if let Some(r) = &received {
                println!(
                    "  rx {} bytes rssi={} {}..",
                    r.frame.len(),
                    r.rssi_dbm,
                    hex::encode(&r.frame[..r.frame.len().min(20)])
                );
            }
            received
        }
    }
}

fn board_boot_profile() -> PhyProfile {
    PhyProfile {
        frequency_hz: 906_875_000,
        bandwidth_hz: 250_000,
        spreading_factor: 11,
        coding_rate_denominator: 5,
        preamble_symbols: 16,
        sync_word: 0x2b,
        explicit_header: true,
        crc: true,
        invert_iq: false,
        tx_power_dbm: 17,
    }
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let modem_port = args.next().unwrap_or_else(|| "COM6".into());
    let runs: u32 = args.next().map(|v| v.parse()).transpose()?.unwrap_or(1);
    let timeout_secs: u64 = args.next().map(|v| v.parse()).transpose()?.unwrap_or(30);
    let timeout = Duration::from_secs(timeout_secs);

    let expected_name = DestinationName::new("retinue", ["node"]);

    let radio = DirectPhySerialLink::open(
        &modem_port,
        board_boot_profile(),
        AirtimeBudget::new(60_000, 60_000),
        DirectPhySerialConfig {
            online_timeout: Duration::from_secs(10),
            transmit_timeout: Duration::from_secs(10),
            ..DirectPhySerialConfig::default()
        },
    )?;
    let mut radio = radio;
    tokio::time::timeout(Duration::from_secs(15), radio.wait_online()).await??;
    println!("modem online: {modem_port} at SF11/250kHz sync 2b");
    let radio = LoggedRadio(radio);

    let endpoint = Endpoint::with_network_stamp_policy(
        PrivateIdentity::from_secret_bytes(&[0x41; 64]),
        stock::stock_policy(),
    );
    endpoint.set_link_mtu(255);
    let interface = endpoint.attach_interface();
    let driver = tokio::spawn(drive(interface, radio));

    let mut passed = 0_u32;
    for run in 1..=runs {
        let started = std::time::Instant::now();
        match one_link(&endpoint, &expected_name, timeout).await {
            Ok((dest, link_id)) => {
                passed += 1;
                println!(
                    "RUN {run} PASS dest={dest} link={link_id} in {:.1}s",
                    started.elapsed().as_secs_f64()
                );
            }
            Err(reason) => println!("RUN {run} FAIL {reason}"),
        }
    }

    driver.abort();
    println!("=== node link: {passed} of {runs} ===");
    Ok(())
}

async fn one_link(
    endpoint: &Endpoint,
    expected_name: &DestinationName,
    timeout: Duration,
) -> Result<(String, String), String> {
    let deadline = tokio::time::Instant::now() + timeout;
    let announce = loop {
        let remaining = deadline
            .checked_duration_since(tokio::time::Instant::now())
            .ok_or("no announce heard")?;
        let announce = tokio::time::timeout(remaining, endpoint.next_announcement())
            .await
            .map_err(|_| "no announce heard")?
            .map_err(|e| format!("announce stream failed: {e}"))?;
        let expected = expected_name.destination_hash(&announce.identity);
        if announce.destination == expected {
            break announce;
        }
        println!("  (ignoring announce for {})", announce.destination);
    };

    let stream = tokio::time::timeout(
        timeout,
        endpoint.open(announce.destination, announce.identity),
    )
    .await
    .map_err(|_| "link open timed out: no proof")?
    .map_err(|e| format!("link open failed: {e}"))?;

    Ok((
        announce.destination.to_string(),
        stream.link_id().to_string(),
    ))
}
