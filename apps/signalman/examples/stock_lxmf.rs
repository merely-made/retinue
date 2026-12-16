//! Signalman's message layer against stock LXMF, driven by
//! `apps/signalman/oracle/stock_lxmf_round_trip.py`.
//!
//! It listens for a Reticulum TCP interface on loopback and prints
//! `LISTENING <port>` and `DESTINATION <hex>`. It then reads `STOCK <hex>`,
//! stock's delivery destination, from stdin, composes one Signalman text to
//! stock, queues it in a `MessageBook`, sends the book's own payload, and prints
//! `SENT <id>` and `TRANSPORT <LXMF hash>`. It then waits for one message from
//! stock, reads it through `incoming_event`, and prints `RECEIVED <id>`, its
//! `TITLE` and `CONTENT` as hex, and `RECEIVED_STATUS <label>`.
//!
//! `RETINUE_STOCK_RNS` names the stock release's stamp rules (1.6.2 by default)
//! and `RETINUE_STOCK_COST`, when set, gives every network stamp one cost, as
//! retinue's `crates/retinue/oracle/stock_rules.py` describes.

use std::collections::HashMap;
use std::io::BufRead;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use outrider::{DeliveredCache, DeliveryAnnounce, StampCost};
use postilion::{Event, Sent};
use retinue::endpoint::Endpoint;
use retinue::identity::PrivateIdentity;
use retinue::network_stamp::NetworkStampPolicy;
use signalman::message::{
    Message, MessageBook, MessageEvent, MessagePeer, QueuedReason, TextMessage, incoming_event,
    sent_event,
};

const SEED: [u8; 64] = [0x5a; 64];
const BODY: &str = "SIGNALMAN BODY";
const STAMP_COST: f64 = 8.0;
/// Stock mines a destination stamp before its announce goes out, which can take minutes.
const WAIT: Duration = Duration::from_secs(600);

fn policy() -> Result<NetworkStampPolicy, String> {
    let version = std::env::var("RETINUE_STOCK_RNS").unwrap_or_else(|_| "1.6.2".into());
    let mut policy = NetworkStampPolicy::for_rns(&version)
        .ok_or("RETINUE_STOCK_RNS: want 1.6.0, 1.6.1 or 1.6.2")?;
    if let Ok(cost) = std::env::var("RETINUE_STOCK_COST") {
        let cost = cost
            .parse::<f64>()
            .ok()
            .and_then(StampCost::from_f64)
            .ok_or("RETINUE_STOCK_COST: want a number")?;
        policy.destination_cost = cost;
        policy.destination_value = cost;
        policy.path_cost = cost;
        policy.path_value = cost;
        policy.link_cost = cost;
    }
    Ok(policy)
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis() as u64)
        .unwrap_or(0)
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let identity = PrivateIdentity::from_secret_bytes(&SEED);
    let endpoint = Arc::new(Endpoint::with_network_stamp_policy(
        identity.clone(),
        policy()?,
    ));
    let address = endpoint.listen_tcp("127.0.0.1:0".parse()?).await?;
    let cost = StampCost::from_f64(STAMP_COST).ok_or("stamp cost")?;
    let announce = DeliveryAnnounce {
        display_name: Some(b"Signalman".to_vec()),
        stamp_cost: Some(cost),
    };
    let destination = outrider::register_delivery(&endpoint, &announce)?;
    println!("LISTENING {}", address.port());
    println!("DESTINATION {destination}");
    let local = MessagePeer::new(
        *destination.as_bytes(),
        Some(*identity.public().ed25519_bytes()),
    );

    let announcing = tokio::spawn({
        let endpoint = Arc::clone(&endpoint);
        async move {
            loop {
                let _ = outrider::announce_delivery(&endpoint, &announce);
                tokio::time::sleep(Duration::from_secs(2)).await;
            }
        }
    });
    let heard = Arc::new(Mutex::new(HashMap::new()));
    let hearing = tokio::spawn({
        let endpoint = Arc::clone(&endpoint);
        let heard = Arc::clone(&heard);
        async move {
            while let Ok(announcement) = endpoint.next_announcement().await {
                heard
                    .lock()
                    .unwrap()
                    .insert(*announcement.destination.as_bytes(), announcement);
            }
        }
    });

    let line = tokio::task::spawn_blocking(|| {
        let mut line = String::new();
        std::io::stdin().lock().read_line(&mut line).map(|_| line)
    })
    .await??;
    let stock: [u8; 16] = line
        .trim()
        .strip_prefix("STOCK ")
        .and_then(|text| hex::decode(text).ok())
        .and_then(|bytes| bytes.try_into().ok())
        .ok_or("expected STOCK <32 hex> on stdin")?;
    let stock_announce = tokio::time::timeout(WAIT, async {
        loop {
            if let Some(found) = heard.lock().unwrap().get(&stock).cloned() {
                return found;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await
    .map_err(|_| "never heard stock's announce")?;

    // 1. Signalman sends to stock, through the same journal path the app uses.
    let message = TextMessage::compose(local, MessagePeer::new(stock, None), now_ms(), BODY)?;
    let id = message.id;
    let mut book = MessageBook::default();
    book.apply(&MessageEvent::OutgoingQueued {
        message: message.into(),
        reason: QueuedReason::Offline,
        observed_unix_ms: now_ms(),
    })?;
    let payload = book.get(id).ok_or("queued")?.message.payload()?;
    let receipt = outrider::send_direct_stamped(
        &endpoint,
        &identity,
        &stock_announce,
        &payload,
        [0; 32],
        100_000,
    )
    .await?;
    println!("SENT {}", hex::encode(id.0));
    println!("TRANSPORT {}", hex::encode(receipt.message_id));
    book.apply(&sent_event(id, &Sent::handed_to_radio(receipt), now_ms()))?;
    println!("STATUS {}", book.get(id).ok_or("sent")?.status.label());

    // 2. Stock sends to Signalman.
    let delivered = DeliveredCache::default();
    let received = tokio::time::timeout(WAIT, async {
        loop {
            let accepted = endpoint.accept_resource().await?;
            match outrider::receive_direct_with_stamp_cost(
                &endpoint,
                accepted,
                &delivered,
                outrider::DEFAULT_MAX_MESSAGE_BYTES,
                Some(cost),
            )
            .await
            {
                Ok(received) => return Ok::<_, Box<dyn std::error::Error>>(received),
                Err(error) => println!("REFUSED {error}"),
            }
        }
    })
    .await
    .map_err(|_| "timed out waiting for stock's message")??;
    let event = incoming_event(&Event::authenticated_message(received), local, now_ms())?;
    let received_id = event.message_id();
    book.apply(&event)?;
    let record = book.get(received_id).ok_or("received")?;
    let Message::Text(text) = &record.message else {
        return Err("a stock text message reads as text".into());
    };
    println!("RECEIVED {}", hex::encode(received_id.0));
    println!("TITLE {}", hex::encode(text.title.as_bytes()));
    println!("CONTENT {}", hex::encode(text.text.as_bytes()));
    println!(
        "RECEIVED_STATUS {}",
        record.status.label().replace(' ', "_")
    );

    // Let the last proof leave before the interface goes.
    tokio::time::sleep(Duration::from_secs(2)).await;
    announcing.abort();
    hearing.abort();
    endpoint.shutdown(Duration::from_secs(2)).await;
    println!("DONE");
    Ok(())
}
