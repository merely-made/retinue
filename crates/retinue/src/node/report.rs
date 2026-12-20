use heapless::Vec as BoundedVec;

use super::InterfaceId;
#[cfg(doc)]
use super::{Action, LINK_TRANSPORT_IDLE, Node, link_request_timeout};
use crate::hash::AddressHash;
use crate::packet::Packet;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TransportCounters {
    pub refused_stamps: u16,
    pub forwarded_announces: u16,
    pub suppressed_rebroadcasts: u16,
    pub refused_rebroadcasts: u16,
    pub capped_announces: u16,
    pub dropped_announces: u16,
    pub forwarded_packets: u16,
    pub expired_routes: u16,
    pub evicted_routes: u16,
    pub expired_bridges: u16,
    pub evicted_bridges: u16,
    pub refused_bridges: u16,
    pub undecodable_link_requests: u16,
    pub unvalidated_link_packets: u16,
    pub hop_limit_dropped: u16,
    pub unroutable_packets: u16,
    pub filtered_packets: u16,
    pub replayed_announces: u16,
    pub stale_announces: u16,
    pub evicted_freshness_rows: u16,
    pub evicted_freshness_blobs: u16,
    pub own_echo_dropped: u16,
    pub duplicate_dropped: u16,
    pub key_mismatch_announces: u16,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PauseAssessment {
    pub pending_handshakes: usize,
    pub inbound_resources: usize,
    pub outbound_resources: usize,
    pub transit_bridges: usize,
    pub earliest_link_expiry: Option<u64>,
    pub latest_link_activity: Option<u64>,
    pub link_expiry_overflow: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PauseBlocked {
    ReturnBoundBeforeNow { now: u64, return_by: u64 },
    ClockBeforeLinkActivity { now: u64, latest_activity: u64 },
    PendingHandshakes { count: usize },
    ActiveResources { inbound: usize, outbound: usize },
    ActiveTransitBridges { count: usize },
    LinkExpiryOverflow,
    LinkExpiresAt { expiry: u64, return_by: u64 },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InterruptionPermission {
    PreserveSessions,
    AllowSessionLoss,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SessionLossNotPermitted;

#[derive(Debug, Default)]
pub struct SessionExpiryReport<const LINKS: usize> {
    pub links: BoundedVec<AddressHash, LINKS>,
    pub pending_links: BoundedVec<AddressHash, LINKS>,
    pub inbound_resources: BoundedVec<AddressHash, LINKS>,
    pub outbound_resources: BoundedVec<AddressHash, LINKS>,
}

#[derive(Debug)]
pub struct InterruptionReport<const LINKS: usize, const ROUTES: usize> {
    pub closed_links: BoundedVec<AddressHash, LINKS>,
    pub close_packets: BoundedVec<Packet, LINKS>,
    pub pending_links: BoundedVec<AddressHash, LINKS>,
    pub inbound_resources: BoundedVec<AddressHash, LINKS>,
    pub outbound_resources: BoundedVec<AddressHash, LINKS>,
    pub transit_bridges: BoundedVec<AddressHash, ROUTES>,
}

impl PauseAssessment {
    pub fn can_pause_through(self, now: u64, return_by: u64) -> Result<(), PauseBlocked> {
        if return_by < now {
            return Err(PauseBlocked::ReturnBoundBeforeNow { now, return_by });
        }
        if let Some(latest_activity) = self.latest_link_activity
            && now < latest_activity
        {
            return Err(PauseBlocked::ClockBeforeLinkActivity {
                now,
                latest_activity,
            });
        }
        if self.pending_handshakes != 0 {
            return Err(PauseBlocked::PendingHandshakes {
                count: self.pending_handshakes,
            });
        }
        if self.inbound_resources != 0 || self.outbound_resources != 0 {
            return Err(PauseBlocked::ActiveResources {
                inbound: self.inbound_resources,
                outbound: self.outbound_resources,
            });
        }
        if self.transit_bridges != 0 {
            return Err(PauseBlocked::ActiveTransitBridges {
                count: self.transit_bridges,
            });
        }
        if self.link_expiry_overflow {
            return Err(PauseBlocked::LinkExpiryOverflow);
        }
        if let Some(expiry) = self.earliest_link_expiry
            && expiry <= return_by
        {
            return Err(PauseBlocked::LinkExpiresAt { expiry, return_by });
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NextHop {
    pub interface: InterfaceId,
    pub via: Option<AddressHash>,
    pub hops: u8,
}
