use std::collections::{HashSet, VecDeque};
use std::sync::atomic::Ordering;

use crate::hash::AddressHash;
use crate::packet::{DestinationType, Packet, PacketType};
use crate::transport::{MemoryProfile, TransitMemory};

use super::shared::Shared;

pub(super) const SEEN_ANNOUNCES: usize = 4096;

pub(super) const VERIFIED_ANNOUNCES: usize = 64;

pub(super) struct LinkPacketMemory {
    sent: HashWindow,
    received: HashWindow,
}

impl LinkPacketMemory {
    pub(super) fn new() -> Self {
        Self {
            sent: HashWindow::new(crate::capacity::desktop::OWN_ECHO_HASHES),
            received: HashWindow::new(crate::capacity::desktop::DUPLICATE_HASHES),
        }
    }

    pub(super) fn note_sent(&mut self, pkt: &Packet) {
        if is_remembered_link_packet(pkt) {
            self.sent.insert(pkt.hash());
        }
    }

    pub(super) fn admit(&mut self, pkt: &Packet) -> LinkPacketAdmission {
        if !is_remembered_link_packet(pkt) {
            return LinkPacketAdmission::New;
        }
        let hash = pkt.hash();
        if self.sent.contains(&hash) {
            LinkPacketAdmission::OwnEcho
        } else if self.received.insert(hash) {
            LinkPacketAdmission::New
        } else {
            LinkPacketAdmission::Duplicate
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum LinkPacketAdmission {
    New,
    OwnEcho,
    Duplicate,
}

fn is_remembered_link_packet(pkt: &Packet) -> bool {
    pkt.packet_type == PacketType::Data
        && pkt.destination_type == DestinationType::Link
        && crate::node::is_deduplicated_link_context(pkt.context)
}

pub(super) struct HashWindow {
    set: HashSet<AddressHash>,
    pub(super) order: VecDeque<AddressHash>,
    capacity: usize,
}

impl HashWindow {
    pub(super) fn new(capacity: usize) -> Self {
        Self {
            set: HashSet::with_capacity(capacity),
            order: VecDeque::with_capacity(capacity),
            capacity,
        }
    }

    pub(super) fn contains(&self, hash: &AddressHash) -> bool {
        self.set.contains(hash)
    }

    pub(super) fn insert(&mut self, hash: AddressHash) -> bool {
        if !self.set.insert(hash) {
            return false;
        }
        self.order.push_back(hash);
        if self.order.len() > self.capacity
            && let Some(oldest) = self.order.pop_front()
        {
            self.set.remove(&oldest);
        }
        true
    }
}

pub(super) type HashList = TransitMemory<HashSet<AddressHash>, u64>;

pub(super) fn hash_list(capacity: usize) -> HashList {
    TransitMemory::new(
        MemoryProfile {
            capacity,
            max_age: None,
        },
        0,
    )
}

pub(crate) const PACKET_HASHES: usize = 32_768;

pub(super) const PATH_REQUEST_TAGS: usize = 16_000;

impl Shared {
    pub(super) fn packet_is_new(&self, context: u8, hash: AddressHash) -> bool {
        if !crate::node::is_deduplicated_link_context(context)
            || self.packet_filter.lock().unwrap().insert(hash, 0)
        {
            return true;
        }
        self.routing_stats
            .filtered_packets
            .fetch_add(1, Ordering::Relaxed);
        false
    }

    pub(super) fn announce_is_new(&self, hash: AddressHash) -> bool {
        let mut g = self.seen_announces.lock().unwrap();
        if g.0.contains(&hash) {
            return false;
        }
        g.0.insert(hash);
        g.1.push_back(hash);
        if g.1.len() > SEEN_ANNOUNCES
            && let Some(old) = g.1.pop_front()
        {
            g.0.remove(&old);
        }
        true
    }
}
