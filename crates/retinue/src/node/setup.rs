use alloc::vec::Vec;

use heapless::Vec as BoundedVec;

use super::{
    AppDataTooLarge, DEFAULT_ANNOUNCE_INTERVAL, FreshnessPolicy, LINK_MTU, LogicalMtuError,
    MIN_LOGICAL_MTU, Node, PayloadLimits, REBROADCAST_SLOTS, TransportConfig, TransportCounters,
};
use crate::address_book::AddressBook;
use crate::announce_freshness::{AnnounceFreshness, AnnounceFreshnessConfig};
use crate::hash::{AddressHash, NameHash};
use crate::identity::PrivateIdentity;
use crate::rebroadcast::Rebroadcasts;
use crate::transport::{MemoryProfile, TransitMemory};

impl<const PEERS: usize, const ACTIONS: usize, const LINKS: usize, const ROUTES: usize>
    Node<PEERS, ACTIONS, LINKS, ROUTES>
{
    pub fn new(identity: PrivateIdentity, name_hash: NameHash) -> Self {
        Self {
            identity,
            name_hash,
            book: AddressBook::with_max_peers(PEERS),
            app_data: Vec::new(),
            payload_limits: PayloadLimits::default(),
            logical_mtu: LINK_MTU,
            refused_payloads: 0,
            transport: TransportConfig::none(),
            stamp_policy: crate::network_stamp::NetworkStampPolicy {
                stamp_destinations: false,
                stamp_path_requests: false,
                max_attempts: super::DEFAULT_LINK_STAMP_ATTEMPTS,
                ..crate::network_stamp::NetworkStampPolicy::rns_1_6_1()
            },
            destination_stamp: None,
            routes: BoundedVec::new(),
            freshness_policy: FreshnessPolicy::for_node(PEERS, ROUTES),
            freshness: AnnounceFreshness::new(AnnounceFreshnessConfig {
                destination_capacity: FreshnessPolicy::for_node(PEERS, ROUTES).max_destinations,
                blob_capacity: 8,
            })
            .expect("nonzero fallback freshness capacity"),
            bridges: BoundedVec::new(),
            transit_filter: TransitMemory::new(
                MemoryProfile {
                    capacity: super::TRANSPORT_DEDUP_HASHES,
                    max_age: Some(super::TRANSPORT_DEDUP_TIMEOUT),
                },
                0,
            ),
            path_request_tags: TransitMemory::new(
                MemoryProfile {
                    capacity: super::PATH_REQUEST_TAGS,
                    max_age: Some(u64::MAX),
                },
                0,
            ),
            reverse: BoundedVec::new(),
            rebroadcasts: Rebroadcasts::new(REBROADCAST_SLOTS),
            announce_caps: BoundedVec::new(),
            sent_link_data: BoundedVec::new(),
            received_link_data: BoundedVec::new(),
            last_announce: None,
            announce_interval: DEFAULT_ANNOUNCE_INTERVAL,
            announced_blob: None,
            links: BoundedVec::new(),
            link_interfaces: BoundedVec::new(),
            pending: BoundedVec::new(),
            first_hop_airtime: BoundedVec::new(),
            interface_modes: BoundedVec::new(),
            interfaces: BoundedVec::new(),
            receivers: BoundedVec::new(),
            max_inbound_resource: crate::resource_transfer::DEFAULT_MAX_RESOURCE_SIZE,
            senders: BoundedVec::new(),
            resource_proofs: BoundedVec::new(),
            iv_counter: 0,
            refused_links: 0,
            expired_links: 0,
            expired_link_requests: 0,
            refused_peers: 0,
            refused_offers: 0,
            transport_counters: TransportCounters::default(),
        }
    }

    pub fn new_with_payload_limits(
        identity: PrivateIdentity,
        name_hash: NameHash,
        limits: PayloadLimits,
    ) -> Self {
        let mut node = Self::new(identity, name_hash);
        node.payload_limits = limits;
        node
    }

    pub fn logical_mtu(&self) -> u32 {
        self.logical_mtu
    }

    pub fn has_active_sessions(&self) -> bool {
        !self.links.is_empty()
            || !self.pending.is_empty()
            || !self.receivers.is_empty()
            || !self.senders.is_empty()
            || !self.bridges.is_empty()
    }

    pub fn set_logical_mtu(&mut self, mtu: u32) -> Result<(), LogicalMtuError> {
        if !(MIN_LOGICAL_MTU..=LINK_MTU).contains(&mtu) {
            return Err(LogicalMtuError::OutOfRange);
        }
        if mtu == self.logical_mtu {
            return Ok(());
        }
        if self.has_active_sessions() {
            return Err(LogicalMtuError::SessionsActive);
        }
        if self.app_data.len() > mtu as usize - MIN_LOGICAL_MTU as usize {
            return Err(LogicalMtuError::AppDataTooLarge);
        }
        self.logical_mtu = mtu;
        Ok(())
    }

    pub fn payload_limits(&self) -> PayloadLimits {
        self.payload_limits
    }

    pub fn refused_payloads(&self) -> u64 {
        self.refused_payloads
    }

    pub fn try_set_app_data(&mut self, app_data: &[u8]) -> Result<(), AppDataTooLarge> {
        if app_data.len() > self.payload_limits.max_app_data
            || app_data.len() > self.logical_mtu as usize - MIN_LOGICAL_MTU as usize
        {
            return Err(AppDataTooLarge);
        }
        self.app_data = app_data.to_vec();
        Ok(())
    }

    pub fn with_app_data(mut self, app_data: &[u8]) -> Self {
        self.try_set_app_data(app_data)
            .expect("node app data limit");
        self
    }

    pub fn with_announce_interval(mut self, interval: u64) -> Self {
        self.announce_interval = interval;
        self
    }

    pub fn with_transport_config(mut self, config: TransportConfig) -> Self {
        self.transport = config;
        self
    }

    pub fn with_freshness_policy(
        mut self,
        policy: FreshnessPolicy,
    ) -> Result<Self, crate::announce_freshness::AnnounceFreshnessConfigError> {
        self.set_freshness_policy(policy)?;
        Ok(self)
    }

    pub fn set_freshness_policy(
        &mut self,
        policy: FreshnessPolicy,
    ) -> Result<
        crate::announce_freshness::AnnounceFreshnessReconfigure,
        crate::announce_freshness::AnnounceFreshnessConfigError,
    > {
        let report = self.freshness.reconfigure(AnnounceFreshnessConfig {
            destination_capacity: policy.max_destinations,
            blob_capacity: policy.max_blobs_per_destination,
        })?;
        self.routes
            .retain(|route| !report.evicted_destinations.contains(&route.key));
        self.transport_counters.evicted_freshness_rows = self
            .transport_counters
            .evicted_freshness_rows
            .saturating_add(u16::try_from(report.evicted_destinations.len()).unwrap_or(u16::MAX));
        self.transport_counters.evicted_freshness_blobs = self
            .transport_counters
            .evicted_freshness_blobs
            .saturating_add(u16::try_from(report.evicted_blobs).unwrap_or(u16::MAX));
        self.freshness_policy = policy;
        Ok(report)
    }

    pub fn freshness_policy(&self) -> FreshnessPolicy {
        self.freshness_policy
    }

    pub fn set_transport_config(&mut self, config: TransportConfig) {
        self.transport = config;
    }

    pub fn transport_config(&self) -> TransportConfig {
        self.transport
    }

    pub fn destination(&self) -> AddressHash {
        crate::destination::destination_hash(self.name_hash, self.identity.hash())
    }

    pub fn peers(&self) -> &AddressBook {
        &self.book
    }

    pub fn link_count(&self) -> usize {
        self.links.len()
    }

    pub fn transport_counters(&self) -> TransportCounters {
        self.transport_counters
    }

    pub fn has_link(&self, link_id: AddressHash) -> bool {
        self.links.iter().any(|(link, _, _)| link.id() == link_id)
    }

    pub fn refused_links(&self) -> u16 {
        self.refused_links
    }

    pub fn expired_links(&self) -> u16 {
        self.expired_links
    }

    pub fn expired_link_requests(&self) -> u16 {
        self.expired_link_requests
    }

    pub fn refused_peers(&self) -> u16 {
        self.refused_peers
    }

    pub fn refused_offers(&self) -> u16 {
        self.refused_offers
    }
}
