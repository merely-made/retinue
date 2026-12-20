#[cfg(doc)]
use super::Node;
use crate::announce;
pub use crate::iface_mode::InterfaceMode;
#[cfg(doc)]
use crate::packet::Packet;

pub const DEFAULT_ANNOUNCE_INTERVAL: u64 = 600_000;

pub const LINK_MTU: u32 = 255;

pub const MIN_LOGICAL_MTU: u32 = (crate::packet::HEADER_MIN_LEN
    + crate::identity::IDENTITY_LEN
    + crate::hash::NAME_HASH_LEN
    + announce::RAND_HASH_LEN
    + crate::identity::SIGNATURE_LEN) as u32;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LogicalMtuError {
    OutOfRange,
    SessionsActive,
    AppDataTooLarge,
}

impl core::fmt::Display for LogicalMtuError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(match self {
            Self::OutOfRange => "logical MTU outside supported radio range",
            Self::SessionsActive => "logical MTU cannot change while sessions are active",
            Self::AppDataTooLarge => "announce application data exceeds logical MTU",
        })
    }
}
impl core::error::Error for LogicalMtuError {}

pub const MAX_RESOURCE_PARTS: usize = 32;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PayloadLimits {
    pub max_ingress_bytes: usize,
    pub max_app_data: usize,
    pub max_link_payload: usize,
    pub max_outbound_resource: usize,
    pub max_resource_parts: usize,
}

impl Default for PayloadLimits {
    fn default() -> Self {
        Self {
            max_ingress_bytes: usize::MAX,
            max_app_data: usize::MAX,
            max_link_payload: usize::MAX,
            max_outbound_resource: usize::MAX,
            max_resource_parts: MAX_RESOURCE_PARTS,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AppDataTooLarge;

impl core::fmt::Display for AppDataTooLarge {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str("node application data exceeds configured limit")
    }
}

impl core::error::Error for AppDataTooLarge {}

pub const RESOURCE_FALLBACK_RTT: u64 = 3_000;

pub const RESOURCE_PROOF_CACHE_TTL: u64 = 120_000;

pub const LINK_IDLE_TIMEOUT: u64 = 900_000;

pub const LINK_ESTABLISHMENT_TIMEOUT_PER_HOP: u64 = 6_000;

pub const fn link_request_timeout(relays: u8) -> u64 {
    LINK_ESTABLISHMENT_TIMEOUT_PER_HOP * (relays as u64 + 2)
}

pub(crate) const fn transit_proof_timeout(relays: u8) -> u64 {
    LINK_ESTABLISHMENT_TIMEOUT_PER_HOP * (relays as u64 + 1)
}

pub const FIRST_HOP_ALLOWANCE_BITS: u64 = 500 * 8;

pub const fn first_hop_airtime(bitrate: u64) -> u64 {
    if bitrate == 0 {
        0
    } else {
        (FIRST_HOP_ALLOWANCE_BITS * 1_000).div_ceil(bitrate)
    }
}

pub const FIRST_HOP_AIRTIME_INTERFACES: usize = 4;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AirtimeTableFull;

impl core::fmt::Display for AirtimeTableFull {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str("first-hop airtime table full")
    }
}
impl core::error::Error for AirtimeTableFull {}
pub const DEFAULT_ROUTE_TTL: u64 = 604_800_000;

pub const ACCESS_POINT_ROUTE_TTL: u64 = 86_400_000;

pub const ROAMING_ROUTE_TTL: u64 = 21_600_000;

impl InterfaceMode {
    pub const fn route_ttl(self, full: u64) -> u64 {
        let cap = match self {
            Self::AccessPoint => ACCESS_POINT_ROUTE_TTL,
            Self::Roaming => ROAMING_ROUTE_TTL,
            _ => return full,
        };
        if full < cap { full } else { cap }
    }
}

pub const INTERFACE_MODE_INTERFACES: usize = 4;

pub(crate) const KNOWN_INTERFACES: usize = 4;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InterfaceModeTableFull;

impl core::fmt::Display for InterfaceModeTableFull {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str("interface mode table full")
    }
}
impl core::error::Error for InterfaceModeTableFull {}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FreshnessPolicy {
    pub max_destinations: usize,
    pub max_blobs_per_destination: usize,
}

impl FreshnessPolicy {
    pub const fn for_node(peers: usize, routes: usize) -> Self {
        Self::for_peers(if peers > routes { peers } else { routes })
    }

    pub const fn for_peers(peers: usize) -> Self {
        Self {
            max_destinations: if peers == 0 { 1 } else { peers },
            max_blobs_per_destination: 8,
        }
    }
}

pub const LINK_TRANSPORT_TIMEOUT: u64 = 3_600_000;

pub const LINK_TRANSPORT_IDLE: u64 = 900_000;

pub const TRANSPORT_DEDUP_TIMEOUT: u64 = 60_000;

pub const TRANSPORT_DEDUP_HASHES: usize = 32;

pub const PATH_REQUEST_TAGS: usize = 8;

pub const REBROADCAST_WINDOW: u64 = 500;

pub const REBROADCAST_GRACE: u64 = 5_000;

pub const LOCAL_REBROADCASTS_MAX: u8 = 2;

pub const ANNOUNCE_CAP_PERCENT: u64 = 2;

pub const QUEUED_ANNOUNCE_LIFE: u64 = 3 * 60 * 60 * 1_000;

pub const REBROADCAST_SLOTS: usize = 8;

pub const QUEUED_ANNOUNCES: usize = 8;

pub const DEFAULT_TRANSPORT_MAX_HOPS: u8 = crate::packet::MAX_HOPS;

pub const REVERSE_TIMEOUT: u64 = 480_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TransportConfig {
    pub relay_announces: bool,
    pub relay_packets: bool,
    pub max_hops: u8,
    pub route_ttl: u64,
    pub bridge_ttl: u64,
}

impl TransportConfig {
    pub const fn none() -> Self {
        Self {
            relay_announces: false,
            relay_packets: false,
            max_hops: 0,
            route_ttl: DEFAULT_ROUTE_TTL,
            bridge_ttl: LINK_TRANSPORT_TIMEOUT,
        }
    }

    pub const fn transit() -> Self {
        Self {
            relay_announces: true,
            relay_packets: true,
            max_hops: DEFAULT_TRANSPORT_MAX_HOPS,
            route_ttl: DEFAULT_ROUTE_TTL,
            bridge_ttl: LINK_TRANSPORT_TIMEOUT,
        }
    }
}

impl Default for TransportConfig {
    fn default() -> Self {
        Self::none()
    }
}
