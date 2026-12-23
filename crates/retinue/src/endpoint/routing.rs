use alloc::vec::Vec;

use std::sync::atomic::{AtomicU64, Ordering};

use super::interface::InterfaceId;
use super::queue::{ClassCounters, QueueCounters, QueueDepths, QueueWeights};
use super::runtime::Endpoint;

pub(super) const MAX_HOPS: u8 = crate::packet::MAX_HOPS;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum InterfaceSelector {
    #[default]
    None,
    All,
    Only(Vec<InterfaceId>),
}

impl InterfaceSelector {
    pub fn allows(&self, iface: InterfaceId) -> bool {
        match self {
            Self::None => false,
            Self::All => true,
            Self::Only(list) => list.contains(&iface),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RoutingPolicy {
    pub forward_announces: bool,
    pub forward_packets: bool,
    pub allowed_ingress: InterfaceSelector,
    pub allowed_egress: InterfaceSelector,
    pub max_hops: u8,
    pub queue_weights: QueueWeights,
    pub queue_depths: QueueDepths,
}

impl Default for RoutingPolicy {
    fn default() -> Self {
        Self::none()
    }
}

impl RoutingPolicy {
    pub const fn none() -> Self {
        Self {
            forward_announces: false,
            forward_packets: false,
            allowed_ingress: InterfaceSelector::None,
            allowed_egress: InterfaceSelector::None,
            max_hops: 0,
            queue_weights: QueueWeights::DEFAULT,
            queue_depths: QueueDepths::DEFAULT,
        }
    }

    pub const fn transit() -> Self {
        Self {
            forward_announces: true,
            forward_packets: true,
            allowed_ingress: InterfaceSelector::All,
            allowed_egress: InterfaceSelector::All,
            max_hops: MAX_HOPS,
            queue_weights: QueueWeights::DEFAULT,
            queue_depths: QueueDepths::DEFAULT,
        }
    }

    pub(super) fn relays_announce_from(&self, iface: InterfaceId) -> bool {
        self.forward_announces && self.allowed_ingress.allows(iface)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RoutingCounters {
    pub forwarded_packets: u64,
    pub unroutable_packets: u64,
    pub forwarded_announces: u64,
    pub suppressed_rebroadcasts: u64,
    pub refused_rebroadcasts: u64,
    pub capped_announces: u64,
    pub dropped_announces: u64,
    pub policy_rejected: u64,
    pub hop_limit_dropped: u64,
    pub ifac_flag_rejected: u64,
    pub filtered_packets: u64,
    pub refused_announces: u64,
    pub held_announces: u64,
    pub held_announces_dropped: u64,
    pub relay_rate_limited_announces: u64,
    pub paths_evicted: u64,
    pub freshness_replays_rejected: u64,
    pub freshness_stale_rejected: u64,
    pub freshness_rows_evicted: u64,
    pub freshness_blobs_evicted: u64,
    pub own_echo_dropped: u64,
    pub duplicate_dropped: u64,
    pub inbound_links_refused: u64,
    pub inbound_links_evicted: u64,
    pub link_queue_dropped: u64,
    pub key_mismatch_announces: u64,
    pub gravity_repoints: u64,
    pub path_requests_answered: u64,
    pub path_requests_searched: u64,
    pub path_requests_egress_limited: u64,
    pub path_requests_ingress_limited: u64,
    pub inbound_data_dropped: u64,
    pub inbound_announces_dropped: u64,
    pub inbound_path_requests_dropped: u64,
    pub inbound_ingress_limited_dropped: u64,
    pub unread_announces_dropped: u64,
    pub unread_singles_dropped: u64,
    pub tunnels_synthesized: u64,
    pub tunnel_paths_restored: u64,
}

#[derive(Debug, Default)]
pub(super) struct RoutingStats {
    pub(super) forwarded_packets: AtomicU64,
    pub(super) unroutable_packets: AtomicU64,
    pub(super) forwarded_announces: AtomicU64,
    pub(super) suppressed_rebroadcasts: AtomicU64,
    pub(super) refused_rebroadcasts: AtomicU64,
    pub(super) capped_announces: AtomicU64,
    pub(super) dropped_announces: AtomicU64,
    pub(super) policy_rejected: AtomicU64,
    pub(super) hop_limit_dropped: AtomicU64,
    pub(super) ifac_flag_rejected: AtomicU64,
    pub(super) filtered_packets: AtomicU64,
    pub(super) refused_announces: AtomicU64,
    pub(super) held_announces: AtomicU64,
    pub(super) held_announces_dropped: AtomicU64,
    pub(super) relay_rate_limited_announces: AtomicU64,
    pub(super) paths_evicted: AtomicU64,
    pub(super) freshness_replays_rejected: AtomicU64,
    pub(super) freshness_stale_rejected: AtomicU64,
    pub(super) freshness_rows_evicted: AtomicU64,
    pub(super) freshness_blobs_evicted: AtomicU64,
    pub(super) own_echo_dropped: AtomicU64,
    pub(super) duplicate_dropped: AtomicU64,
    pub(super) inbound_links_refused: AtomicU64,
    pub(super) inbound_links_evicted: AtomicU64,
    pub(super) link_queue_dropped: AtomicU64,
    pub(super) key_mismatch_announces: AtomicU64,
    pub(super) gravity_repoints: AtomicU64,
    pub(super) path_requests_answered: AtomicU64,
    pub(super) path_requests_searched: AtomicU64,
    pub(super) path_requests_egress_limited: AtomicU64,
    pub(super) path_requests_ingress_limited: AtomicU64,
    pub(super) inbound_data_dropped: AtomicU64,
    pub(super) inbound_announces_dropped: AtomicU64,
    pub(super) inbound_path_requests_dropped: AtomicU64,
    pub(super) inbound_ingress_limited_dropped: AtomicU64,
    pub(super) unread_announces_dropped: AtomicU64,
    pub(super) unread_singles_dropped: AtomicU64,
    pub(super) tunnels_synthesized: AtomicU64,
    pub(super) tunnel_paths_restored: AtomicU64,
}

impl RoutingStats {
    fn snapshot(&self) -> RoutingCounters {
        RoutingCounters {
            forwarded_packets: self.forwarded_packets.load(Ordering::Relaxed),
            unroutable_packets: self.unroutable_packets.load(Ordering::Relaxed),
            forwarded_announces: self.forwarded_announces.load(Ordering::Relaxed),
            suppressed_rebroadcasts: self.suppressed_rebroadcasts.load(Ordering::Relaxed),
            refused_rebroadcasts: self.refused_rebroadcasts.load(Ordering::Relaxed),
            capped_announces: self.capped_announces.load(Ordering::Relaxed),
            dropped_announces: self.dropped_announces.load(Ordering::Relaxed),
            policy_rejected: self.policy_rejected.load(Ordering::Relaxed),
            hop_limit_dropped: self.hop_limit_dropped.load(Ordering::Relaxed),
            ifac_flag_rejected: self.ifac_flag_rejected.load(Ordering::Relaxed),
            filtered_packets: self.filtered_packets.load(Ordering::Relaxed),
            refused_announces: self.refused_announces.load(Ordering::Relaxed),
            held_announces: self.held_announces.load(Ordering::Relaxed),
            held_announces_dropped: self.held_announces_dropped.load(Ordering::Relaxed),
            relay_rate_limited_announces: self.relay_rate_limited_announces.load(Ordering::Relaxed),
            paths_evicted: self.paths_evicted.load(Ordering::Relaxed),
            freshness_replays_rejected: self.freshness_replays_rejected.load(Ordering::Relaxed),
            freshness_stale_rejected: self.freshness_stale_rejected.load(Ordering::Relaxed),
            freshness_rows_evicted: self.freshness_rows_evicted.load(Ordering::Relaxed),
            freshness_blobs_evicted: self.freshness_blobs_evicted.load(Ordering::Relaxed),
            own_echo_dropped: self.own_echo_dropped.load(Ordering::Relaxed),
            duplicate_dropped: self.duplicate_dropped.load(Ordering::Relaxed),
            inbound_links_refused: self.inbound_links_refused.load(Ordering::Relaxed),
            inbound_links_evicted: self.inbound_links_evicted.load(Ordering::Relaxed),
            link_queue_dropped: self.link_queue_dropped.load(Ordering::Relaxed),
            key_mismatch_announces: self.key_mismatch_announces.load(Ordering::Relaxed),
            gravity_repoints: self.gravity_repoints.load(Ordering::Relaxed),
            path_requests_answered: self.path_requests_answered.load(Ordering::Relaxed),
            path_requests_searched: self.path_requests_searched.load(Ordering::Relaxed),
            path_requests_egress_limited: self.path_requests_egress_limited.load(Ordering::Relaxed),
            path_requests_ingress_limited: self
                .path_requests_ingress_limited
                .load(Ordering::Relaxed),
            inbound_data_dropped: self.inbound_data_dropped.load(Ordering::Relaxed),
            inbound_announces_dropped: self.inbound_announces_dropped.load(Ordering::Relaxed),
            inbound_path_requests_dropped: self
                .inbound_path_requests_dropped
                .load(Ordering::Relaxed),
            inbound_ingress_limited_dropped: self
                .inbound_ingress_limited_dropped
                .load(Ordering::Relaxed),
            unread_announces_dropped: self.unread_announces_dropped.load(Ordering::Relaxed),
            unread_singles_dropped: self.unread_singles_dropped.load(Ordering::Relaxed),
            tunnels_synthesized: self.tunnels_synthesized.load(Ordering::Relaxed),
            tunnel_paths_restored: self.tunnel_paths_restored.load(Ordering::Relaxed),
        }
    }
}

impl Endpoint {
    pub fn enable_routing(&self) {
        self.set_routing_policy(RoutingPolicy::transit());
    }

    pub fn set_routing_policy(&self, policy: RoutingPolicy) {
        let (weights, depths) = (policy.queue_weights, policy.queue_depths);
        *self.shared.routing.lock().unwrap() = policy;
        for i in self.shared.interfaces.lock().unwrap().iter() {
            i.outbound.set_policy(weights, depths);
        }
    }

    pub fn queue_counters(&self) -> QueueCounters {
        let mut out = QueueCounters::default();
        for i in self.shared.interfaces.lock().unwrap().iter() {
            let (sent, dropped) = i.outbound.counters();
            out.sent.add(ClassCounters::from_array(sent));
            out.dropped.add(ClassCounters::from_array(dropped));
        }
        out
    }

    pub fn outbound_queue_depth(&self) -> usize {
        self.shared
            .interfaces
            .lock()
            .unwrap()
            .iter()
            .map(|interface| interface.outbound.depth())
            .sum()
    }

    pub fn routing_policy(&self) -> RoutingPolicy {
        self.shared.routing.lock().unwrap().clone()
    }

    pub fn routing_counters(&self) -> RoutingCounters {
        self.shared.routing_stats.snapshot()
    }
}
