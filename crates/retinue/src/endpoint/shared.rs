use alloc::vec::Vec;

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::Instant;

use tokio::sync::{mpsc, oneshot};

use crate::address_book::AddressBook;
use crate::announce::{TimebaseGenerator, VerifiedAnnounces};
use crate::announce_admission::AnnounceAdmission;
use crate::hash::AddressHash;
use crate::identity::PrivateIdentity;
use crate::iface_mode::{ModeFlags, announce_permitted};
use crate::link::{self, Link};
use crate::link_liveness::Liveness;
use crate::packet::{DestinationType, Packet, PacketType};
use crate::resource::Advertisement;
use crate::resource_transfer::PROOF_CACHE_ANSWERS;

use super::announces::{AnnounceFreshnessState, HeldAnnounces};
use super::dedup::{HashList, LinkPacketMemory, VERIFIED_ANNOUNCES};
use super::discovery::Discovery;
use super::facts::{LinkDirection, LinkFactKind, LinkRemoteFact, PeerAnnounce};
use super::iface_policy::IfacePolicy;
use super::inbound::{Accepted, AcceptedResource, InboundLinks};
use super::inbound_queue::InboundTx;
use super::interface::{Iface, InterfaceId, QueueAdmission};
use super::known_destinations::BookPersistence;
use super::local::LocalState;
use super::paths::PathEntry;
use super::queue::TrafficClass;
use super::rebroadcast::Rebroadcasting;
use super::registration::{RatchetPersistence, Registered};
use super::resource_session::RESOURCE_PROOF_CACHE_TTL;
use super::routing::{RoutingPolicy, RoutingStats};
use super::single::{PendingReceipt, ReceivedSingle};
use super::stream::StreamFault;
use super::transit::{LinkBridge, ReverseEntry};
use super::tunnel::Tunnels;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Lifecycle {
    Running,
    Quiescing,
    Closed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Quiesce {
    Started,
    InProgress,
    Closed,
}

pub(super) struct LinkEntry {
    pub(super) link: Link,
    pub(super) kind: LinkKind,
    pub(super) iface: InterfaceId,
    pub(super) direction: LinkDirection,
    pub(super) remote: LinkRemoteFact,
    pub(super) liveness: Liveness,
    pub(super) lost: Arc<AtomicBool>,
}

pub(super) enum LinkKind {
    BestEffort {
        inbound: mpsc::Sender<Vec<u8>>,
        fault: Arc<Mutex<Option<StreamFault>>>,
    },
    Reliable { packets: mpsc::Sender<Packet> },
    Resource { packets: mpsc::Sender<Packet> },
}

impl LinkKind {
    pub(super) fn fact_kind(&self) -> LinkFactKind {
        match self {
            Self::BestEffort { .. } => LinkFactKind::BestEffort,
            Self::Reliable { .. } => LinkFactKind::Reliable,
            Self::Resource { .. } => LinkFactKind::Resource,
        }
    }
}

type Links = Arc<Mutex<HashMap<AddressHash, LinkEntry>>>;

pub(super) struct Shared {
    pub(super) network_stamps: Mutex<super::network_stamps::NetworkStamps>,
    pub(super) lifecycle: Mutex<Lifecycle>,
    pub(super) closed_notify: tokio::sync::Notify,
    pub(super) identity: PrivateIdentity,
    pub(super) address_book: Mutex<AddressBook>,
    pub(super) book_persistence: Mutex<Option<BookPersistence>>,
    pub(super) links: Links,
    pub(super) registered: Mutex<Vec<Registered>>,
    pub(super) ratchet_persistence: Mutex<Option<RatchetPersistence>>,
    pub(super) announce_timebases: Mutex<HashMap<AddressHash, TimebaseGenerator>>,
    pub(super) interfaces: Mutex<Vec<Iface>>,
    pub(super) inbound_queue: InboundTx,
    pub(super) accepted_tx: mpsc::UnboundedSender<Accepted>,
    pub(super) reliable_accepted_tx: mpsc::UnboundedSender<Accepted>,
    pub(super) resource_accepted_tx: mpsc::UnboundedSender<AcceptedResource>,
    pub(super) announce_tx: mpsc::UnboundedSender<PeerAnnounce>,
    pub(super) announce_sequence: AtomicU64,
    pub(super) single_tx: mpsc::UnboundedSender<ReceivedSingle>,
    pub(super) pending: Mutex<HashMap<AddressHash, oneshot::Sender<(Link, InterfaceId)>>>,
    pub(super) pending_links: Mutex<HashMap<AddressHash, link::PendingLink>>,
    pub(super) next_iface_id: AtomicU32,
    pub(super) routing: Mutex<RoutingPolicy>,
    pub(super) routing_stats: RoutingStats,
    pub(super) diagnostic_generation: AtomicU64,
    pub(super) diagnostic_barrier: RwLock<()>,
    pub(super) relay_jitter_ms: AtomicU64,
    pub(super) rebroadcasts: Mutex<Rebroadcasting>,
    pub(super) rebroadcast_wake: tokio::sync::Notify,
    pub(super) reliable_initial_rtt_ms: AtomicU64,
    pub(super) reliable_max_window: AtomicU32,
    pub(super) reliable_decoded_frame_limit: AtomicUsize,
    pub(super) first_hop_airtime_ms: Mutex<HashMap<InterfaceId, u64>>,
    pub(super) iface_policies: Mutex<HashMap<InterfaceId, IfacePolicy>>,
    pub(super) link_mtu: AtomicU32,
    pub(super) inbound_link_proofs: Mutex<HashMap<AddressHash, (Packet, Instant)>>,
    pub(super) inbound: Mutex<InboundLinks>,
    pub(super) resource_proofs: Mutex<HashMap<AddressHash, (Packet, Instant, u8)>>,
    pub(super) path_table: Mutex<HashMap<AddressHash, PathEntry>>,
    pub(super) seen_announces: Mutex<(HashSet<AddressHash>, VecDeque<AddressHash>)>,
    pub(super) verified_announces: Mutex<VerifiedAnnounces<VERIFIED_ANNOUNCES>>,
    pub(super) link_packets: Mutex<LinkPacketMemory>,
    pub(super) packet_filter: Mutex<HashList>,
    pub(super) path_request_tags: Mutex<HashList>,
    pub(super) announce_freshness: Mutex<AnnounceFreshnessState>,
    pub(super) route_ttl_ms: AtomicU64,
    pub(super) announce_admission: Mutex<AnnounceAdmission>,
    pub(super) announce_admission_started: tokio::time::Instant,
    pub(super) held_announces: Mutex<HeldAnnounces>,
    pub(super) held_release_tasks: Mutex<HashSet<InterfaceId>>,
    pub(super) held_release_wake: tokio::sync::Notify,
    pub(super) path_request_budget: Mutex<HashMap<AddressHash, Instant>>,
    pub(super) path_request_stamps: Mutex<VecDeque<Instant>>,
    pub(super) link_transport: Mutex<HashMap<AddressHash, LinkBridge>>,
    pub(super) reverse_table: Mutex<HashMap<AddressHash, ReverseEntry>>,
    pub(super) single_receipts: Mutex<HashMap<AddressHash, PendingReceipt>>,
    pub(super) implicit_proofs: AtomicBool,
    pub(super) tasks: Mutex<Vec<tokio::task::AbortHandle>>,
    pub(super) drainable: Mutex<Vec<tokio::task::JoinHandle<()>>>,
    pub(super) active_resources: AtomicUsize,
    pub(super) resource_notify: tokio::sync::Notify,
    pub(super) local: LocalState,
    pub(super) tunnels: Tunnels,
    pub(super) discovery: Discovery,
}

impl Shared {
    pub(super) fn write_diagnostic<T>(&self, change: impl FnOnce() -> (T, bool)) -> T {
        let _barrier = self.diagnostic_barrier.write().unwrap();
        let (value, changed) = change();
        if changed {
            self.diagnostic_generation.fetch_add(1, Ordering::AcqRel);
        }
        value
    }

    pub(super) fn capture_diagnostic<T>(&self, mut capture: impl FnMut() -> T) -> (u64, T) {
        loop {
            let _barrier = self.diagnostic_barrier.read().unwrap();
            let before = self.diagnostic_generation.load(Ordering::Acquire);
            let value = capture();
            let after = self.diagnostic_generation.load(Ordering::Acquire);
            if before == after {
                return (after, value);
            }
        }
    }

    pub(super) fn remove_link(&self, id: AddressHash) {
        self.write_diagnostic(|| {
            let removed = self.links.lock().unwrap().remove(&id).is_some();
            ((), removed)
        });
        self.inbound.lock().unwrap().slots.remove(&id);
        self.resource_proofs.lock().unwrap().remove(&id);
    }

    pub(super) fn queue_link_packet(&self, packets: &mpsc::Sender<Packet>, pkt: Packet) {
        if let Err(mpsc::error::TrySendError::Full(_)) = packets.try_send(pkt) {
            self.routing_stats
                .link_queue_dropped
                .fetch_add(1, Ordering::Relaxed);
        }
    }

    pub(super) fn keep_resource_proof(&self, link: AddressHash, proof: Packet) {
        let now = Instant::now();
        let mut proofs = self.resource_proofs.lock().unwrap();
        proofs.retain(|_, (_, kept, _)| now.duration_since(*kept) < RESOURCE_PROOF_CACHE_TTL);
        proofs.insert(link, (proof, now, 0));
    }

    pub(super) fn resend_resource_proof(
        &self,
        link: AddressHash,
        matches: impl FnOnce(&Packet) -> bool,
    ) -> Option<Packet> {
        let mut proofs = self.resource_proofs.lock().unwrap();
        let (proof, kept, answers) = proofs.get_mut(&link)?;
        if kept.elapsed() >= RESOURCE_PROOF_CACHE_TTL
            || *answers >= PROOF_CACHE_ANSWERS
            || !matches(proof)
        {
            return None;
        }
        *answers += 1;
        Some(proof.clone())
    }

    pub(super) fn proof_for_advertisement(
        &self,
        link: AddressHash,
        advertisement: &Packet,
    ) -> Option<Packet> {
        if !self.resource_proofs.lock().unwrap().contains_key(&link) {
            return None;
        }
        let entry = self
            .links
            .lock()
            .unwrap()
            .get(&link)
            .map(|e| e.link.clone())?;
        let plain = entry.decrypt(advertisement).ok()?;
        let advertised = Advertisement::parse(&plain).ok()?;
        self.resend_resource_proof(link, |proof| {
            crate::resource::parse_proof(&proof.payload)
                .is_some_and(|(hash, _)| hash[..] == advertised.resource_hash[..])
        })
    }

    pub(super) fn is_running(&self) -> bool {
        *self.lifecycle.lock().unwrap() == Lifecycle::Running
    }

    pub(super) fn is_closed(&self) -> bool {
        *self.lifecycle.lock().unwrap() == Lifecycle::Closed
    }

    pub(super) fn begin_quiesce(&self) -> Quiesce {
        let mut state = self.lifecycle.lock().unwrap();
        match *state {
            Lifecycle::Running => {
                *state = Lifecycle::Quiescing;
                Quiesce::Started
            }
            Lifecycle::Quiescing => Quiesce::InProgress,
            Lifecycle::Closed => Quiesce::Closed,
        }
    }

    pub(super) fn mark_closed(&self) -> bool {
        let mut state = self.lifecycle.lock().unwrap();
        if *state == Lifecycle::Closed {
            false
        } else {
            *state = Lifecycle::Closed;
            true
        }
    }

    pub(super) fn begin_resource(&self) -> bool {
        let state = self.lifecycle.lock().unwrap();
        if *state != Lifecycle::Running {
            return false;
        }
        self.active_resources.fetch_add(1, Ordering::AcqRel);
        true
    }

    pub(super) fn end_resource(&self) {
        let previous = self.active_resources.fetch_sub(1, Ordering::AcqRel);
        debug_assert!(previous > 0);
        self.resource_notify.notify_waiters();
    }

    pub(super) fn broadcast(&self, pkt: Packet) {
        let policies = self.iface_policies.lock().unwrap().clone();
        let announce = pkt.packet_type == PacketType::Announce;
        for i in self.interfaces.lock().unwrap().iter() {
            let policy = policies.get(&i.id).copied().unwrap_or_default();
            if policy.outgoing
                && (!announce || announce_permitted(i.mode, None, true, ModeFlags::default()))
            {
                let _ = i.push(pkt.clone(), TrafficClass::Control);
            }
        }
    }

    pub(super) fn push_to(
        &self,
        iface: InterfaceId,
        pkt: Packet,
        class: TrafficClass,
    ) -> QueueAdmission {
        if !self.iface_policy(iface).outgoing {
            return QueueAdmission::Refused;
        }
        self.interfaces
            .lock()
            .unwrap()
            .iter()
            .find(|i| i.id == iface)
            .map_or(QueueAdmission::Refused, |i| i.push(pkt, class))
    }

    pub(super) fn first_hop_airtime(&self, iface: InterfaceId) -> u64 {
        match self.iface_policy(iface).bitrate_bps {
            Some(bps) => crate::node::first_hop_airtime(bps),
            None => self
                .first_hop_airtime_ms
                .lock()
                .unwrap()
                .get(&iface)
                .copied()
                .unwrap_or(0),
        }
    }

    pub(super) fn first_hop_airtimes(&self) -> HashMap<InterfaceId, u64> {
        let mut airtimes = self.first_hop_airtime_ms.lock().unwrap().clone();
        for (id, policy) in self.iface_policies.lock().unwrap().iter() {
            if let Some(bps) = policy.bitrate_bps {
                airtimes.insert(*id, crate::node::first_hop_airtime(bps));
            }
        }
        airtimes.retain(|_, airtime| *airtime > 0);
        airtimes
    }

    pub(super) fn send_on(&self, iface: InterfaceId, pkt: Packet) {
        self.send_on_class(iface, pkt, TrafficClass::Interactive);
    }

    pub(super) fn send_on_class(&self, iface: InterfaceId, pkt: Packet, class: TrafficClass) {
        let _ = self.try_send_on_class(iface, pkt, class);
    }

    pub(super) fn try_send_on_class(
        &self,
        iface: InterfaceId,
        pkt: Packet,
        class: TrafficClass,
    ) -> bool {
        if class != TrafficClass::Transit {
            self.link_packets.lock().unwrap().note_sent(&pkt);
        }
        let addressed = self.address_for(iface, pkt);
        matches!(
            self.push_to(iface, addressed, class),
            QueueAdmission::Queued
        )
    }

    pub(super) fn address_for(&self, iface: InterfaceId, mut pkt: Packet) -> Packet {
        let route = self
            .path_table
            .lock()
            .unwrap()
            .get(&pkt.destination)
            .map(|entry| entry.transport);
        if route.is_some()
            && pkt.packet_type != PacketType::Announce
            && !matches!(
                pkt.destination_type,
                DestinationType::Plain | DestinationType::Group
            )
        {
            self.mark_path_used(pkt.destination);
        }
        pkt.address_via(route.flatten());
        let _ = iface;
        pkt
    }
}
