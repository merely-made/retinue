use std::io::{BufRead, Write};
use std::time::Duration;

use postilion::{Event, Radio, Sent, Station, StationConfig};
use retinue::identity::{IDENTITY_LEN, PrivateIdentity};
use zeroize::Zeroize;

const PATIENCE: Duration = Duration::from_secs(75);

fn station_identity_from_env() -> Result<PrivateIdentity, Box<dyn std::error::Error>> {
    let encoded = std::env::var("SIGNALMAN_STATION_SECRET_HEX").map_err(|_| {
        std::io::Error::new(
            std::io::ErrorKind::NotFound,
            "SIGNALMAN_STATION_SECRET_HEX is required; use the Mere Signalman port for managed credentials",
        )
    })?;
    let mut bytes = hex::decode(encoded)
        .map_err(|error| std::io::Error::new(std::io::ErrorKind::InvalidInput, error))?;
    let mut secret: [u8; IDENTITY_LEN] = bytes.as_slice().try_into().map_err(|_| {
        std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            format!(
                "SIGNALMAN_STATION_SECRET_HEX decoded to {} bytes, need {IDENTITY_LEN}",
                bytes.len()
            ),
        )
    })?;
    bytes.zeroize();
    let identity = PrivateIdentity::from_secret_bytes(&secret);
    secret.zeroize();
    Ok(identity)
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let port = args
        .next()
        .ok_or("usage: park PORT [NAME] [BW_KHZ] [phy|rnode]")?;
    let name = args.next().unwrap_or_else(|| "me".into());
    let bandwidth_hz = args
        .next()
        .map(|value| value.parse::<u32>())
        .transpose()?
        .unwrap_or(250)
        * 1_000;
    let radio = match args.next().as_deref() {
        None => Radio::default(),
        Some(mode) => Radio::parse(mode)
            .ok_or_else(|| format!("unknown radio mode {mode}, want phy or rnode"))?,
    };

    let mut config = StationConfig::new(port.clone(), name.clone(), station_identity_from_env()?);
    config.bandwidth_hz = bandwidth_hz;
    config.radio = radio;
    let mut station = Station::open(config).await?;

    println!("radio: {port} online ({radio:?})");
    println!("you are {}  ({name})", station.address());
    println!("commands: /peers  /to <prefix>  /quit");

    let (lines_tx, mut lines) = tokio::sync::mpsc::unbounded_channel::<String>();
    std::thread::spawn(move || {
        for line in std::io::stdin().lock().lines().map_while(Result::ok) {
            if lines_tx.send(line).is_err() {
                return;
            }
        }
    });

    let mut recipient: Option<String> = None;
    print!("> ");
    std::io::stdout().flush()?;

    loop {
        tokio::select! {
            event = station.next_event() => {
                let Some(event) = event else { break };
                match event {
                    Event::PeerAppeared(peer) => println!("\n[peer] {} appeared", peer.destination),
                    Event::Message { from, payload, .. } => println!(
                        "\n[{from}] {}: {}",
                        String::from_utf8_lossy(&payload.title),
                        String::from_utf8_lossy(&payload.content),
                    ),
                    Event::Dropped(reason) => println!("\n[dropped] {reason}"),
                }
                print!("> ");
                std::io::stdout().flush()?;
            }
            line = lines.recv() => {
                let Some(line) = line else { break };
                let line = line.trim().to_string();
                if line == "/quit" {
                    return Ok(());
                } else if line == "/peers" {
                    let peers = station.peers();
                    if peers.is_empty() {
                        println!("(nobody heard yet)");
                    }
                    for peer in &peers {
                        println!("  {} cost={:?}", peer.destination, peer.stamp_cost);
                    }
                } else if let Some(prefix) = line.strip_prefix("/to ") {
                    let prefix = prefix.trim().to_string();
                    match station.find(&prefix) {
                        Some(peer) => println!("talking to {}", peer.destination),
                        None => println!("holding {prefix} until they are heard"),
                    }
                    recipient = Some(prefix);
                } else if !line.is_empty() {
                    match recipient.clone() {
                        None => println!("pick someone first: /peers then /to <prefix>"),
                        Some(prefix) => match station.send_text(&prefix, &line, PATIENCE).await? {
                            Sent::HandedToRadio { mode, .. } => {
                                println!("(handed to radio via {mode:?})")
                            }
                            Sent::NoSuchPeer => {
                                println!("nobody matching {prefix} announced in time")
                            }
                        },
                    }
                }
                print!("> ");
                std::io::stdout().flush()?;
            }
        }
    }

    println!("(no more input; still listening, Ctrl-C to stop)");
    let _ = tokio::signal::ctrl_c().await;
    Ok(())
}
