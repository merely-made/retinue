use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use outrider::{
    DEFAULT_MAX_MESSAGE_BYTES, DeliveryAnnounce, LxmfPayload, Verification, announce_delivery,
    receive_direct_with_stamp_cost_and_resource_config, register_delivery,
    send_direct_stamped_with_resource_config,
};
use retinue::endpoint::{Endpoint, ResourceTransferConfig};
use retinue::hash::AddressHash;
use retinue::identity::PrivateIdentity;
use retinue::iface::tulle::drive;
use tokio::sync::mpsc;
use tulle::airtime::AirtimeBudget;
use tulle::direct_phy_serial::{DirectPhySerialConfig, DirectPhySerialLink};
use tulle::serial::{RNodeSerialLink, SerialPumpConfig};

use crate::held::Held;
use crate::management::{self, ManagementState};
use crate::{Error, Event, Peer, Radio, Sent, StationConfig, StationRadioConfig, profile};

const STAMP_ATTEMPT_BUDGET: u64 = 1 << 12;

const RADIO_RESOURCE_REQUEST_WINDOW: usize = 1;

pub struct Station {
    endpoint: Arc<Endpoint>,
    identity: PrivateIdentity,
    name: String,
    address: AddressHash,
    management: Arc<Mutex<ManagementState>>,
    radio_config: StationRadioConfig,
    resource_config: ResourceTransferConfig,
    events: mpsc::UnboundedReceiver<Event>,
    tasks: Vec<tokio::task::JoinHandle<()>>,
    driver: tokio::task::AbortHandle,
}

impl Station {
    pub async fn open(config: StationConfig) -> Result<Self, Error> {
        let identity = config.identity.clone();
        let radio_config = StationRadioConfig::from(&config);
        let mut profile = profile(config.bandwidth_hz);
        profile.tx_power_dbm = config.tx_power_dbm;
        let params = tulle::lora::LoRaParams::try_from(profile).map_err(|_| Error::Profile)?;
        let resource_config = radio_resource_config(&params, config.resource_timeout);

        let endpoint = Arc::new(Endpoint::with_network_stamp_policy(
            identity.clone(),
            config.network_stamps,
        ));
        if let Some(storage) = &config.stamp_storage {
            endpoint.set_destination_stamp_store(retinue::endpoint::StampDirectory::in_storage(
                storage,
            ));
        }
        endpoint.set_link_mtu(255);
        let interface = endpoint.attach_interface();
        endpoint.set_first_hop_airtime(interface.id(), params.time_on_air(500));

        let driver = match config.radio {
            Radio::Phy => {
                let mut radio = DirectPhySerialLink::open(
                    &config.port,
                    profile,
                    AirtimeBudget::new(60_000, 60_000),
                    DirectPhySerialConfig {
                        online_timeout: Duration::from_secs(10),
                        transmit_timeout: Duration::from_secs(10),
                        ..DirectPhySerialConfig::default()
                    },
                )
                .map_err(|error| Error::Radio(error.to_string()))?;
                tokio::time::timeout(Duration::from_secs(15), radio.wait_online())
                    .await
                    .map_err(|_| Error::RadioTimeout)?
                    .map_err(|error| Error::Radio(error.to_string()))?;
                tokio::spawn(drive(interface, radio))
            }
            Radio::Rnode => {
                let mut radio = RNodeSerialLink::open(
                    &config.port,
                    params,
                    AirtimeBudget::new(60_000, 60_000),
                    SerialPumpConfig::default(),
                )
                .map_err(|error| Error::Radio(error.to_string()))?;
                tokio::time::timeout(Duration::from_secs(25), radio.wait_online())
                    .await
                    .map_err(|_| Error::RadioTimeout)?
                    .map_err(|error| Error::Radio(error.to_string()))?;
                tokio::spawn(drive(interface, radio))
            }
        };

        let announce = DeliveryAnnounce::named(config.name.as_bytes().to_vec());
        let address = register_delivery(&endpoint, &announce)
            .map_err(|error| Error::Lxmf(error.to_string()))?;

        let _ = announce_delivery(&endpoint, &announce);

        let (events_tx, events) = mpsc::unbounded_channel();
        let management = Arc::new(Mutex::new(ManagementState::new(
            config.announce_history_bound,
        )));
        let held = Arc::new(Held::default());
        let mut tasks = Vec::new();

        tasks.push(tokio::spawn({
            let endpoint = Arc::clone(&endpoint);
            let announce = announce.clone();
            let interval = config.announce_interval;
            async move {
                loop {
                    tokio::time::sleep(interval).await;
                    let _ = announce_delivery(&endpoint, &announce);
                }
            }
        }));

        tasks.push(tokio::spawn({
            let endpoint = Arc::clone(&endpoint);
            let management = Arc::clone(&management);
            let events_tx = events_tx.clone();
            let held = Arc::clone(&held);
            async move {
                while let Ok(heard) = endpoint.next_announcement().await {
                    let peer = Peer::from_announce(heard);
                    let released = held.release(&endpoint, peer.destination, now_secs());
                    let fresh = management
                        .lock()
                        .unwrap()
                        .observe(peer.clone(), Instant::now());
                    if fresh && events_tx.send(Event::PeerAppeared(peer)).is_err() {
                        return;
                    }
                    if released
                        .into_iter()
                        .any(|event| events_tx.send(event).is_err())
                    {
                        return;
                    }
                }
            }
        }));

        tasks.push(tokio::spawn(serve_deliveries(
            Arc::clone(&endpoint),
            Arc::clone(&held),
            events_tx,
            resource_config,
        )));

        Ok(Self {
            endpoint,
            identity,
            name: config.name,
            address,
            management,
            radio_config,
            resource_config,
            events,
            tasks,
            driver: driver.abort_handle(),
        })
    }

    pub fn address(&self) -> AddressHash {
        self.address
    }

    pub fn peers(&self) -> Vec<Peer> {
        self.management.lock().unwrap().peers()
    }

    pub fn find(&self, prefix: &str) -> Option<Peer> {
        self.management
            .lock()
            .unwrap()
            .peers()
            .into_iter()
            .find(|peer| peer.destination.to_string().starts_with(prefix))
    }

    pub async fn next_event(&mut self) -> Option<Event> {
        self.events.recv().await
    }

    pub fn announce(&self) {
        let announce = DeliveryAnnounce::named(self.name.as_bytes().to_vec());
        let _ = announce_delivery(&self.endpoint, &announce);
    }

    pub async fn send_text(
        &self,
        prefix: &str,
        body: &str,
        patience: Duration,
    ) -> Result<Sent, Error> {
        self.send_bytes(prefix, self.name.as_bytes(), body.as_bytes(), patience)
            .await
    }

    pub async fn send_bytes(
        &self,
        prefix: &str,
        title: &[u8],
        body: &[u8],
        patience: Duration,
    ) -> Result<Sent, Error> {
        let payload = LxmfPayload::text(now_secs(), title, body);
        self.send_payload(prefix, &payload, patience).await
    }

    pub async fn send_payload(
        &self,
        prefix: &str,
        payload: &LxmfPayload,
        patience: Duration,
    ) -> Result<Sent, Error> {
        let deadline = std::time::Instant::now() + patience;
        let peer = loop {
            if let Some(peer) = self.find(prefix) {
                break peer;
            }
            if std::time::Instant::now() >= deadline {
                return Ok(Sent::NoSuchPeer);
            }
            tokio::time::sleep(Duration::from_secs(1)).await;
        };

        let receipt = send_direct_stamped_with_resource_config(
            &self.endpoint,
            &self.identity,
            &peer.announce,
            payload,
            self.stamp_seed(),
            STAMP_ATTEMPT_BUDGET,
            self.resource_config,
        )
        .await
        .map_err(|error| Error::Lxmf(error.to_string()))?;
        Ok(Sent::handed_to_radio(receipt))
    }

    fn stamp_seed(&self) -> [u8; 32] {
        let mut seed = [0_u8; 32];
        let _ = getrandom::fill(&mut seed);
        seed
    }

    pub fn endpoint(&self) -> &Arc<Endpoint> {
        &self.endpoint
    }

    pub fn management_snapshot(&self) -> management::ManagementSnapshot {
        self.management_snapshot_at(Instant::now())
    }

    pub fn management_snapshot_at(&self, captured_at: Instant) -> management::ManagementSnapshot {
        management::ManagementSnapshot::capture(
            &self.endpoint,
            *self.identity.public(),
            self.address,
            &self.name,
            &self.radio_config,
            &self.management,
            captured_at,
        )
    }
}

impl Drop for Station {
    fn drop(&mut self) {
        self.driver.abort();
        for task in &self.tasks {
            task.abort();
        }
    }
}

async fn serve_deliveries(
    endpoint: Arc<Endpoint>,
    held: Arc<Held>,
    events_tx: mpsc::UnboundedSender<Event>,
    resource_config: ResourceTransferConfig,
) {
    let mut receiving = tokio::task::JoinSet::new();
    loop {
        let accepted = tokio::select! {
            accepted = endpoint.accept_resource() => accepted,
            Some(_) = receiving.join_next(), if !receiving.is_empty() => continue,
        };
        let Ok(accepted) = accepted else {
            return;
        };
        let endpoint = Arc::clone(&endpoint);
        let held = Arc::clone(&held);
        let events_tx = events_tx.clone();
        receiving.spawn(async move {
            let events = match receive_direct_with_stamp_cost_and_resource_config(
                &endpoint,
                accepted,
                &held.delivered,
                DEFAULT_MAX_MESSAGE_BYTES,
                None,
                resource_config,
            )
            .await
            {
                Ok(received) if received.verification == Verification::SourceUnknown => {
                    held.hold(&endpoint, received, now_secs())
                }
                Ok(received) => vec![Event::authenticated_message(received)],
                Err(error) => vec![Event::Dropped(error.to_string())],
            };
            for event in events {
                let _ = events_tx.send(event);
            }
        });
    }
}

pub(crate) fn radio_resource_config(
    params: &tulle::lora::LoRaParams,
    timeout: Duration,
) -> ResourceTransferConfig {
    ResourceTransferConfig {
        timeout,
        retry_interval: tulle::pacing::resource_retry(params, false),
        request_window: RADIO_RESOURCE_REQUEST_WINDOW,
    }
}

fn now_secs() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use outrider::{
        DeliveryAnnounce, LxmfPayload, announce_delivery, register_delivery, send_direct,
    };
    use retinue::endpoint::{Endpoint, ResourceTransferConfig};
    use retinue::identity::PrivateIdentity;

    use super::*;

    fn connect(a: &Endpoint, b: &Endpoint) {
        let (mut a_out, a_sink) = a.attach_interface().split();
        let (mut b_out, b_sink) = b.attach_interface().split();
        tokio::spawn(async move {
            while let Some(packet) = a_out.recv().await {
                if !b_sink.deliver(packet) {
                    break;
                }
            }
        });
        tokio::spawn(async move {
            while let Some(packet) = b_out.recv().await {
                if !a_sink.deliver(packet) {
                    break;
                }
            }
        });
    }

    #[tokio::test]
    async fn a_silent_link_does_not_hold_later_deliveries() {
        let sender_identity = PrivateIdentity::from_secret_bytes(&[0x51; 64]);
        let sender = Arc::new(Endpoint::with_network_stamp_policy(
            sender_identity.clone(),
            retinue::network_stamp::NetworkStampPolicy::rns_1_6_0(),
        ));
        let receiver = Arc::new(Endpoint::with_network_stamp_policy(
            PrivateIdentity::from_secret_bytes(&[0x61; 64]),
            retinue::network_stamp::NetworkStampPolicy::rns_1_6_0(),
        ));
        connect(&sender, &receiver);
        let sender_announce = DeliveryAnnounce::named(b"Sender".to_vec());
        let receiver_announce = DeliveryAnnounce::named(b"Receiver".to_vec());
        register_delivery(&sender, &sender_announce).unwrap();
        register_delivery(&receiver, &receiver_announce).unwrap();
        announce_delivery(&receiver, &receiver_announce).unwrap();
        let peer = tokio::time::timeout(Duration::from_secs(2), sender.next_announcement())
            .await
            .unwrap()
            .unwrap();
        announce_delivery(&sender, &sender_announce).unwrap();
        tokio::time::timeout(Duration::from_secs(2), receiver.next_announcement())
            .await
            .unwrap()
            .unwrap();

        let (events_tx, mut events) = mpsc::unbounded_channel();
        let config = ResourceTransferConfig {
            timeout: Duration::from_secs(30),
            ..ResourceTransferConfig::default()
        };
        let serving = tokio::spawn(serve_deliveries(
            Arc::clone(&receiver),
            Arc::new(Held::default()),
            events_tx,
            config,
        ));

        let _silent = sender
            .open_resource(peer.destination, peer.identity)
            .await
            .unwrap();
        let payload = LxmfPayload::text(1_760_000_000.0, b"", b"after the stall".to_vec());
        send_direct(&sender, &sender_identity, &peer, &payload)
            .await
            .unwrap();

        let event = tokio::time::timeout(Duration::from_secs(5), events.recv())
            .await
            .expect("a later delivery must not wait out the silent link")
            .unwrap();
        assert!(matches!(event, Event::Message { .. }), "{event:?}");
        serving.abort();
    }
}
