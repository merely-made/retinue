use alloc::vec::Vec;
use core::cell::Cell;
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use crate::hash::AddressHash;
use crate::link;
use crate::packet::{MTU, Packet, PacketType};

use crate::transport::{
    self, BridgeRecord, BridgeUndo, Carriage, Refusal, Transit, forward_hop, record_reverse,
};

use super::announces::duration_ticks;
use super::interface::{InterfaceId, QueueAdmission};
use super::queue::TrafficClass;
use super::routing::RoutingPolicy;
use super::shared::Shared;

pub(super) const LINK_TRANSPORT_TTL: Duration = Duration::from_secs(3600);

pub(super) const LINK_TRANSPORT_IDLE: Duration =
    Duration::from_millis(crate::node::LINK_TRANSPORT_IDLE);

#[cfg(not(test))]
pub(super) const LINK_TRANSPORT_CAPACITY: usize = DESKTOP_LINK_TRANSPORT_CAPACITY;
#[cfg(test)]
pub(super) const LINK_TRANSPORT_CAPACITY: usize = 4;

pub(crate) const DESKTOP_LINK_TRANSPORT_CAPACITY: usize = 4096;

pub(super) type LinkBridge = transport::LinkBridge<Instant>;

pub(super) const REVERSE_TIMEOUT: Duration = Duration::from_secs(8 * 60);

#[cfg(not(test))]
pub(super) const REVERSE_TABLE_CAPACITY: usize = DESKTOP_REVERSE_TABLE_CAPACITY;
#[cfg(test)]
pub(super) const REVERSE_TABLE_CAPACITY: usize = 4;

pub(crate) const DESKTOP_REVERSE_TABLE_CAPACITY: usize = 4096;

pub(super) type ReverseEntry = transport::ReverseEntry<Instant>;

pub(super) fn make_room<V, A: Ord>(
    table: &mut HashMap<AddressHash, V>,
    capacity: usize,
    expired: impl Fn(&V) -> bool,
    age: impl Fn(&V) -> A,
) -> Option<V> {
    if table.len() < capacity {
        return None;
    }
    table.retain(|_, entry| !expired(entry));
    if table.len() < capacity {
        return None;
    }
    let oldest = table.iter().min_by_key(|(_, entry)| age(entry))?.0;
    let oldest = *oldest;
    table.remove(&oldest)
}

impl Shared {
    #[cfg(test)]
    pub(super) fn remember_reverse(
        &self,
        packet: AddressHash,
        received: InterfaceId,
        outbound: InterfaceId,
    ) {
        self.send_with_reverse(packet, received, outbound, || true);
    }

    fn send_with_reverse(
        &self,
        packet: AddressHash,
        received: InterfaceId,
        outbound: InterfaceId,
        send: impl FnOnce() -> bool,
    ) -> bool {
        let now = Instant::now();
        let mut table = self.reverse_table.lock().unwrap();
        let mut displaced = Vec::new();
        let entry = ReverseEntry {
            received,
            outbound,
            at: now,
        };
        let timeout = duration_ticks(REVERSE_TIMEOUT);
        record_reverse(
            &mut *table,
            packet,
            entry,
            REVERSE_TABLE_CAPACITY,
            timeout,
            |gone| displaced.push(gone),
        );
        let accepted = send();
        if !accepted {
            transport::restore_reverse(&mut *table, &packet, displaced.into_iter().rev());
        }
        accepted
    }

    #[cfg(test)]
    pub(super) fn take_reverse(
        &self,
        packet: AddressHash,
        arrived: InterfaceId,
    ) -> Option<InterfaceId> {
        let mut table = self.reverse_table.lock().unwrap();
        let timeout = duration_ticks(REVERSE_TIMEOUT);
        transport::take_reverse(&mut *table, &packet, arrived, Instant::now(), timeout)
    }

    pub(super) fn carry_back(
        &self,
        proof: &Packet,
        arrived: InterfaceId,
        policy: &RoutingPolicy,
    ) -> Transit<InterfaceId> {
        let mut table = self.reverse_table.lock().unwrap();
        transport::reverse_proof(
            &mut *table,
            &proof.destination,
            arrived,
            false,
            proof.hops,
            Instant::now(),
            duration_ticks(REVERSE_TIMEOUT),
            &carriage(policy, arrived),
            |out| policy.allowed_egress.allows(out),
        )
    }
}

impl Shared {
    pub(super) fn forget_reverse_via(&self, iface: InterfaceId) {
        let mut table = self.reverse_table.lock().unwrap();
        transport::forget_interface(&mut *table, iface, |entry| [entry.received, entry.outbound]);
    }
}

pub(super) fn carriage(policy: &RoutingPolicy, iface: InterfaceId) -> Carriage {
    Carriage {
        on: policy.forward_packets,
        ingress: policy.allowed_ingress.allows(iface),
        max_hops: policy.max_hops,
    }
}

pub(super) fn count_refusal(shared: &Shared, refusal: Refusal) {
    let stats = &shared.routing_stats;
    let counter = match refusal {
        Refusal::ThirdInterface | Refusal::Unvalidated | Refusal::Ingress | Refusal::Egress => {
            &stats.policy_rejected
        }
        Refusal::HopLimit => &stats.hop_limit_dropped,
        Refusal::Unroutable => &stats.unroutable_packets,
        Refusal::Duplicate => return,
    };
    counter.fetch_add(1, Ordering::Relaxed);
}

pub(super) fn count_carriage_off(shared: &Shared) {
    shared
        .routing_stats
        .policy_rejected
        .fetch_add(1, Ordering::Relaxed);
}

pub(super) fn forward(
    shared: &Arc<Shared>,
    from: InterfaceId,
    pkt: Packet,
    policy: &RoutingPolicy,
    addressed: bool,
) -> Option<Packet> {
    let hashed = Cell::new(None);
    let decision = forward_hop(
        addressed,
        pkt.hops,
        &carriage(policy, from),
        || {
            let hash = pkt.hash();
            hashed.set(Some(hash));
            shared.packet_is_new(pkt.context, hash)
        },
        || shared.path_entry(pkt.destination),
        |out| policy.allowed_egress.allows(out),
    );
    let route = match decision {
        Transit::Local => return Some(pkt),
        Transit::CarriageOff => {
            count_carriage_off(shared);
            return Some(pkt);
        }
        Transit::Refused(refusal) => {
            count_refusal(shared, refusal);
            return None;
        }
        Transit::Carry(route) => route,
    };
    let hash = hashed.get().unwrap_or_else(|| pkt.hash());
    let (dest, out) = (pkt.destination, route.iface);
    let mut pkt = pkt;
    let mut admitted = None;
    if pkt.packet_type == PacketType::LinkRequest {
        let link_id = link::link_id(&pkt).unwrap_or(hash);
        let Some(undo) = admit_link_request(shared, from, out, route.hops, link_id, &mut pkt)
        else {
            shared
                .routing_stats
                .policy_rejected
                .fetch_add(1, Ordering::Relaxed);
            return None;
        };
        admitted = Some((link_id, undo));
    }
    let via = Address::Via(route.transport);
    let accepted = if pkt.packet_type == PacketType::LinkRequest {
        carry_on(shared, out, pkt, policy, via)
    } else {
        shared.send_with_reverse(hash, from, out, || carry_on(shared, out, pkt, policy, via))
    };
    if accepted {
        shared.mark_path_used(dest);
    } else if let Some((link_id, undo)) = admitted {
        transport::unsent_request(&mut *shared.link_transport.lock().unwrap(), &link_id, undo);
    }
    None
}

fn admit_link_request(
    shared: &Shared,
    from: InterfaceId,
    out: InterfaceId,
    hops: u8,
    link_id: AddressHash,
    pkt: &mut Packet,
) -> Option<BridgeUndo<Instant, ()>> {
    let limit = [from, out]
        .into_iter()
        .filter_map(|iface| shared.link_mtu_on(iface))
        .min();
    if shared.signals_mtu(out) == Some(false) && limit.is_none_or(|l| l >= MTU as u32) {
        link::strip_request_mtu(pkt);
    } else if let Some(limit) = limit
        && link::clamp_request_mtu(pkt, limit).is_err()
    {
        return None;
    }
    let allowance =
        crate::node::transit_proof_timeout(hops).saturating_add(shared.first_hop_airtime(out));
    let now = Instant::now();
    let mut bridges = shared.link_transport.lock().unwrap();
    let ttl = duration_ticks(LINK_TRANSPORT_TTL);
    transport::sweep_bridges(&mut *bridges, now, ttl, |_, _| {});
    let (record, undo) = transport::admit_request(
        &mut *bridges,
        link_id,
        pkt.destination,
        from,
        out,
        now,
        now + Duration::from_millis(allowance),
        LINK_TRANSPORT_CAPACITY,
        duration_ticks(LINK_TRANSPORT_IDLE),
    );
    (record != BridgeRecord::Refused).then_some(undo)
}

pub(super) fn forward_on(
    shared: &Arc<Shared>,
    out: InterfaceId,
    pkt: Packet,
    policy: &RoutingPolicy,
) -> bool {
    let via = shared
        .path_table
        .lock()
        .unwrap()
        .get(&pkt.destination)
        .and_then(|entry| entry.transport);
    carry_on(shared, out, pkt, policy, Address::Via(via))
}

pub(super) fn forward_reverse_proof_on(
    shared: &Arc<Shared>,
    out: InterfaceId,
    pkt: Packet,
    policy: &RoutingPolicy,
) -> bool {
    carry_on(shared, out, pkt, policy, Address::Keep)
}

#[derive(Clone, Copy)]
enum Address {
    Keep,
    Via(Option<AddressHash>),
}

fn carry_on(
    shared: &Arc<Shared>,
    out: InterfaceId,
    mut pkt: Packet,
    policy: &RoutingPolicy,
    address: Address,
) -> bool {
    if !policy.allowed_egress.allows(out) {
        shared
            .routing_stats
            .policy_rejected
            .fetch_add(1, Ordering::Relaxed);
        return false;
    }
    if pkt.hops.saturating_add(1) >= policy.max_hops {
        shared
            .routing_stats
            .hop_limit_dropped
            .fetch_add(1, Ordering::Relaxed);
        return false;
    }
    pkt.hops += 1;
    if let Address::Via(via) = address {
        pkt.header_type = crate::packet::HeaderType::Type1;
        pkt.transport = None;
        pkt.address_via(via);
    }
    let accepted = matches!(
        shared.push_to(out, pkt, TrafficClass::Transit),
        QueueAdmission::Queued
    );
    if accepted {
        shared
            .routing_stats
            .forwarded_packets
            .fetch_add(1, Ordering::Relaxed);
    }
    accepted
}
