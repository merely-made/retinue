extern crate alloc;

use core::fmt::Write as _;

use embassy_time::{Duration, Instant};
use lora_phy::DelayNs;
use lora_phy::mod_traits::RadioKind;
use radio_face::{EventKind, Text, UiEvent};
use retinue::announce::{ANNOUNCE_NONCE_LEN, AnnounceBlob, TimebaseGenerator};
use retinue::hash::AddressHash;
use retinue::node::{Action, Actions, InterfaceId, Node};
use retinue::packet::{Packet, PacketType};

use crate::channel::{Channel, ChannelInfo, Event};
use crate::executive::Executive;
use crate::link::{Flow, HostLink};
pub use crate::node_echo::Echo;
use crate::node_echo::{EchoOutcome, echo_resource};

mod host;

pub const RADIO: InterfaceId = 0;

const BEAT: Duration = Duration::from_secs(5);

const MAX_LINE: usize = 2 * selvage::MAX_RADIO_FRAME_LEN + 40;

const ANNOUNCE_RETRY_MAX_BEATS: u8 = 32;

pub const LINK_UNANSWERED: &str = "link unanswered";

#[derive(Debug)]
pub enum NodeChannelConfigError {
    Mtu(retinue::node::LogicalMtuError),
    Timebase(retinue::announce::TimebaseError),
}

pub struct NodeChannel<const PEERS: usize = 32, const ACTIONS: usize = 8, const LINKS: usize = 4> {
    pub(super) node: Node<PEERS, ACTIONS, LINKS>,
    carrier: crate::retinue_carrier::RetinueCarrier,
    line: heapless::Vec<u8, MAX_LINE>,
    line_lost: bool,
    replay: Option<alloc::boxed::Box<Node<PEERS, ACTIONS, LINKS>>>,
    pub(super) unsent: u16,
    announce_unsent: u16,
    unseeded: u16,
    timebase_exhausted: u16,
    timebase: TimebaseGenerator,
    undecoded: u16,
    echo: Echo,
    echoes: u16,
    echo_refused: u16,
    pub(super) heard: heapless::Vec<(AddressHash, u64), 8>,
    pub(super) last_event: Option<UiEvent>,
    announce_retry_in: u8,
    announce_retry_wait: u8,
}

impl<const PEERS: usize, const ACTIONS: usize, const LINKS: usize>
    NodeChannel<PEERS, ACTIONS, LINKS>
{
    pub fn new(
        node: Node<PEERS, ACTIONS, LINKS>,
        lease: crate::announce_reservation::ActiveLease,
        echo: Echo,
        max_inbound_resource: usize,
    ) -> Result<Self, retinue::announce::TimebaseError> {
        Self::build(node, lease, Default::default(), echo, max_inbound_resource)
    }

    pub fn new_with_carrier(
        mut node: Node<PEERS, ACTIONS, LINKS>,
        lease: crate::announce_reservation::ActiveLease,
        carrier: crate::retinue_carrier::RetinueCarrier,
        echo: Echo,
        max_inbound_resource: usize,
    ) -> Result<Self, NodeChannelConfigError> {
        carrier
            .configure_node(&mut node)
            .map_err(NodeChannelConfigError::Mtu)?;
        Self::build(node, lease, carrier, echo, max_inbound_resource)
            .map_err(NodeChannelConfigError::Timebase)
    }

    fn build(
        mut node: Node<PEERS, ACTIONS, LINKS>,
        lease: crate::announce_reservation::ActiveLease,
        carrier: crate::retinue_carrier::RetinueCarrier,
        echo: Echo,
        max_inbound_resource: usize,
    ) -> Result<Self, retinue::announce::TimebaseError> {
        crate::node_echo::limit_inbound(&mut node, max_inbound_resource);
        Ok(Self {
            node,
            carrier,
            line: heapless::Vec::new(),
            line_lost: false,
            replay: None,
            unsent: 0,
            announce_unsent: 0,
            unseeded: 0,
            timebase_exhausted: 0,
            timebase: TimebaseGenerator::firmware_lease(lease.floor(), lease.reserved_through())?,
            undecoded: 0,
            echo,
            echoes: 0,
            echo_refused: 0,
            heard: heapless::Vec::new(),
            last_event: None,
            announce_retry_in: 0,
            announce_retry_wait: 0,
        })
    }

    pub fn follow(
        &mut self,
        source: crate::node_relay::RelaySource,
        profile: &selvage::PhyProfile,
    ) {
        crate::node_relay::follow(&mut self.node, source, RADIO, profile);
    }

    pub fn node(&self) -> &Node<PEERS, ACTIONS, LINKS> {
        &self.node
    }

    fn now() -> u64 {
        Instant::now().as_millis()
    }

    fn next_announce_blob(
        timebase: &mut TimebaseGenerator,
        _scheduled_at: u64,
        nonce: [u8; ANNOUNCE_NONCE_LEN],
    ) -> Result<AnnounceBlob, retinue::announce::TimebaseError> {
        let ordinal = timebase.next(0)?;
        AnnounceBlob::mint(nonce, ordinal)
    }

    fn announce_blob_if_due(
        timebase: &mut TimebaseGenerator,
        due: bool,
        scheduled_at: u64,
        nonce: [u8; ANNOUNCE_NONCE_LEN],
    ) -> Result<Option<AnnounceBlob>, retinue::announce::TimebaseError> {
        if !due {
            return Ok(None);
        }
        Self::next_announce_blob(timebase, scheduled_at, nonce).map(Some)
    }

    async fn perform<L, RK, DLY>(
        &mut self,
        exec: &mut Executive<'_, RK, DLY>,
        link: &mut L,
        actions: Actions<ACTIONS>,
    ) -> Flow
    where
        L: HostLink,
        RK: RadioKind,
        DLY: DelayNs,
    {
        let _ = link;
        let mut echo: Option<Actions<ACTIONS>> = None;
        for action in actions {
            match action {
                Action::Send { packet, .. } => {
                    let own = is_own_announce(self.node.destination(), &packet);
                    if !self.transmit(exec, packet).await && own {
                        self.announce_unsent = self.announce_unsent.saturating_add(1);
                    }
                }
                Action::Resource {
                    link_id,
                    data,
                    metadata,
                } => {
                    let entropy = || {
                        let mut random_hash = [0_u8; retinue::resource::RANDOM_HASH_LEN];
                        let mut iv = [0_u8; retinue::token::IV_LEN];
                        (exec.random(&mut random_hash).is_ok() && exec.random(&mut iv).is_ok())
                            .then_some((random_hash, iv))
                    };
                    match echo_resource(
                        self.echo,
                        &mut self.node,
                        RADIO,
                        link_id,
                        &data,
                        metadata.as_deref(),
                        entropy,
                        Self::now(),
                    ) {
                        EchoOutcome::Off => {}
                        EchoOutcome::Unseeded => self.unseeded = self.unseeded.saturating_add(1),
                        EchoOutcome::Started(actions) => {
                            let mut label = Text::<24>::empty();
                            let _ = write!(&mut label, "echo {}b", data.len());
                            self.echoes = self.echoes.saturating_add(1);
                            self.note_event(EventKind::Delivered, label.as_str());
                            echo = Some(actions);
                        }
                        EchoOutcome::Refused => {
                            self.echo_refused = self.echo_refused.saturating_add(1)
                        }
                    }
                }
                Action::Learned { destination } => {
                    self.note_heard(destination, Self::now());
                }
                Action::LinkUp { .. } => {
                    self.note_event(EventKind::Info, "link up");
                }
                Action::LinkDown { .. } => {
                    self.note_event(EventKind::Info, "link down");
                }
                Action::LinkRequestTimedOut { .. } => {
                    self.note_event(EventKind::Failed, LINK_UNANSWERED);
                }
                Action::Data { .. } => {}
            }
        }
        if let Some(actions) = echo {
            for action in actions {
                if let Action::Send { packet, .. } = action {
                    self.transmit(exec, packet).await;
                }
            }
        }
        Flow::Continue
    }

    async fn transmit<RK, DLY>(&mut self, exec: &mut Executive<'_, RK, DLY>, packet: Packet) -> bool
    where
        RK: RadioKind,
        DLY: DelayNs,
    {
        let Ok(bytes) = self.carrier.encode(&packet) else {
            self.unsent = self.unsent.saturating_add(1);
            return false;
        };
        if bytes.len() > selvage::MAX_RADIO_FRAME_LEN
            || exec.transmit(&bytes).await != selvage::TX_ACCEPTED
        {
            self.unsent = self.unsent.saturating_add(1);
            return false;
        }
        let status = exec.status_mut();
        status.tx_frames = status.tx_frames.saturating_add(1);
        status.last_tx = radio_face::TxResult::Sent {
            frame_len: bytes.len() as u16,
        };
        exec.publish(radio_face::LedSignal::Activity);
        true
    }
}

fn is_own_announce(own: AddressHash, packet: &Packet) -> bool {
    packet.packet_type == PacketType::Announce && packet.destination == own
}

impl<const PEERS: usize, const ACTIONS: usize, const LINKS: usize> ChannelInfo
    for NodeChannel<PEERS, ACTIONS, LINKS>
{
    fn at_boundary(&self) -> bool {
        self.line.is_empty()
    }

    fn heartbeat(&self) -> Option<Duration> {
        Some(BEAT)
    }

    fn wake_at(&self) -> Option<Instant> {
        self.node.next_deadline().map(Instant::from_millis)
    }

    fn without_host(&self) -> bool {
        true
    }
}

impl<L, RK, DLY, const PEERS: usize, const ACTIONS: usize, const LINKS: usize> Channel<L, RK, DLY>
    for NodeChannel<PEERS, ACTIONS, LINKS>
where
    L: HostLink,
    RK: RadioKind,
    DLY: DelayNs,
{
    async fn start(&mut self, exec: &mut Executive<'_, RK, DLY>, link: &mut L) -> Flow {
        exec.request_rx();
        exec.publish_host(self.face_snapshot(Self::now()));
        let mut line = [0_u8; 64];
        let text = b"channel=node state=node-timebase-v1 dest=";
        line[..text.len()].copy_from_slice(text);
        let mut at = text.len();
        for byte in &self.node.destination().as_slice()[..4] {
            line[at] = hex_digit(byte >> 4);
            line[at + 1] = hex_digit(byte & 0x0f);
            at += 2;
        }
        line[at] = b'\r';
        line[at + 1] = b'\n';
        Flow::from(link.write_all(&line[..at + 2]).await)
    }

    async fn serve(
        &mut self,
        exec: &mut Executive<'_, RK, DLY>,
        link: &mut L,
        event: Event<'_>,
    ) -> Flow {
        match event {
            Event::RadioFrame { frame, rssi, snr } => {
                let Ok(packet) = self.carrier.decode(frame) else {
                    self.undecoded = self.undecoded.saturating_add(1);
                    return Flow::Continue;
                };
                let status = exec.status_mut();
                status.rx_frames = status.rx_frames.saturating_add(1);
                status.last_rx = Some(radio_face::RxSummary {
                    frame_len: frame.len() as u16,
                    rssi_dbm: rssi,
                    snr_tenths_db: snr.saturating_mul(10),
                });
                status.last_wake = radio_face::WakeSource::Radio;
                exec.publish(radio_face::LedSignal::Activity);

                let actions = self.node.ingest(RADIO, &packet, Self::now());
                self.perform(exec, link, actions).await
            }
            Event::Beat => {
                exec.publish_host(self.face_snapshot(Self::now()));

                if self.announce_retry_in > 0 {
                    self.announce_retry_in -= 1;
                    if self.announce_retry_in == 0 {
                        self.node.retry_announce();
                    }
                }

                let now = Self::now();
                let due = self.node.announce_due(now);
                let blob = if due {
                    let mut nonce = [0_u8; ANNOUNCE_NONCE_LEN];
                    if exec.random(&mut nonce).is_err() {
                        self.unseeded = self.unseeded.saturating_add(1);
                        None
                    } else {
                        match Self::announce_blob_if_due(&mut self.timebase, due, now, nonce) {
                            Ok(blob) => blob,
                            Err(_) => {
                                self.timebase_exhausted = self.timebase_exhausted.saturating_add(1);
                                self.note_event(EventKind::Failed, "timebase exhausted");
                                None
                            }
                        }
                    }
                } else {
                    None
                };
                let actions = self.node.poll(now, RADIO, blob.as_ref());
                let unsent_before = self.announce_unsent;
                let flow = self.perform(exec, link, actions).await;

                if self.announce_unsent != unsent_before {
                    self.announce_retry_wait = self
                        .announce_retry_wait
                        .max(1)
                        .saturating_mul(2)
                        .min(ANNOUNCE_RETRY_MAX_BEATS);
                    self.announce_retry_in = self.announce_retry_wait;
                } else if self.announce_retry_in == 0 {
                    self.announce_retry_wait = 0;
                }
                flow
            }
            Event::Wake => {
                let actions = self.node.poll(Self::now(), RADIO, None);
                self.perform(exec, link, actions).await
            }
            Event::HostBytes(bytes) => {
                for &byte in bytes {
                    if byte != b'\n' {
                        if self.line.push(byte).is_err() {
                            self.line_lost = true;
                            self.line.clear();
                        }
                        continue;
                    }
                    let overran = core::mem::take(&mut self.line_lost);
                    let mut line = core::mem::take(&mut self.line);
                    if line.last() == Some(&b'\r') {
                        line.pop();
                    }
                    let flow = if overran {
                        Flow::from(link.write_all(b"line too long\r\n").await)
                    } else {
                        self.on_line(exec, link, &line).await
                    };
                    if flow == Flow::Detach {
                        return flow;
                    }
                }
                Flow::Continue
            }
        }
    }
}

fn hex_digit(nibble: u8) -> u8 {
    match nibble {
        0..=9 => b'0' + nibble,
        _ => b'a' + (nibble - 10),
    }
}

#[cfg(test)]
mod tests;
