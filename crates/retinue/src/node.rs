use alloc::vec::Vec;

use heapless::Vec as BoundedVec;

use crate::address_book::AddressBook;
use crate::announce::AnnounceBlob;
use crate::announce_freshness::AnnounceFreshness;
use crate::hash::{AddressHash, NameHash};
use crate::identity::PrivateIdentity;
use crate::link::{Link, PendingLink};
use crate::link_liveness::Liveness;
use crate::packet::Packet;
use crate::rebroadcast::{AnnounceCap, Rebroadcasts};
use crate::resource_transfer::{SegmentedReceiver, SegmentedSender};

mod action;
mod ingest;
mod links;
mod params;
mod poll;
mod rebroadcast;
mod report;
mod resources;
mod routes;
mod session;
mod setup;
mod stamps;
mod tables;
#[cfg(test)]
mod tests;
mod transit;

pub use action::{Action, Actions, InterfaceId};
pub use params::*;
pub use report::*;
pub use stamps::{DEFAULT_LINK_STAMP_ATTEMPTS, NodeAnnounceError};
#[cfg(feature = "tokio")]
pub(crate) use tables::is_deduplicated_link_context;
use tables::{Bridges, HashMemory, ReversePaths, Routes};

pub struct Node<
    const PEERS: usize = 32,
    const ACTIONS: usize = 8,
    const LINKS: usize = 4,
    const ROUTES: usize = 16,
> {
    identity: PrivateIdentity,
    name_hash: NameHash,
    book: AddressBook,
    app_data: Vec<u8>,
    payload_limits: PayloadLimits,
    logical_mtu: u32,
    refused_payloads: u64,
    transport: TransportConfig,
    stamp_policy: crate::network_stamp::NetworkStampPolicy,
    destination_stamp: Option<[u8; crate::network_stamp::STAMP_LEN]>,
    routes: Routes<ROUTES>,
    freshness: AnnounceFreshness,
    freshness_policy: FreshnessPolicy,
    bridges: Bridges<ROUTES>,
    reverse: ReversePaths<ROUTES>,
    rebroadcasts: Rebroadcasts,
    announce_caps: BoundedVec<(InterfaceId, AnnounceCap), FIRST_HOP_AIRTIME_INTERFACES>,
    transit_filter: HashMemory<TRANSPORT_DEDUP_HASHES>,
    path_request_tags: HashMemory<PATH_REQUEST_TAGS>,
    sent_link_data: BoundedVec<AddressHash, { crate::capacity::small::OWN_ECHO_HASHES }>,
    received_link_data: BoundedVec<AddressHash, { crate::capacity::small::DUPLICATE_HASHES }>,
    last_announce: Option<u64>,
    announce_interval: u64,
    announced_blob: Option<AnnounceBlob>,
    links: BoundedVec<(Link, Packet, Liveness), LINKS>,
    link_interfaces: BoundedVec<(AddressHash, InterfaceId), LINKS>,
    pending: BoundedVec<(PendingLink, AddressHash, u64, u64), LINKS>,
    first_hop_airtime: BoundedVec<(InterfaceId, u64), FIRST_HOP_AIRTIME_INTERFACES>,
    interface_modes: BoundedVec<(InterfaceId, InterfaceMode), INTERFACE_MODE_INTERFACES>,
    interfaces: BoundedVec<InterfaceId, KNOWN_INTERFACES>,
    receivers: BoundedVec<(AddressHash, SegmentedReceiver, u64), LINKS>,
    max_inbound_resource: usize,
    senders: BoundedVec<(AddressHash, SegmentedSender<Vec<u8>>, u64), LINKS>,
    resource_proofs: BoundedVec<(AddressHash, Packet, u64, u8), LINKS>,
    iv_counter: u32,
    refused_links: u16,
    expired_links: u16,
    expired_link_requests: u16,
    refused_peers: u16,
    refused_offers: u16,
    transport_counters: TransportCounters,
}
