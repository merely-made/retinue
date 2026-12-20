use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Instant;

use tokio::sync::mpsc;

use crate::link::{self, Inbound, LinkMode, LinkTrailer};
use crate::link_liveness::Liveness;
use crate::packet::{DestinationType, Packet, PacketType};
use crate::transport::{RouteTouch, Transit, admit_crossing, cross_gate, crossed};

use super::announces::{admit_verified_announce, duration_ticks};
use super::dedup::LinkPacketAdmission;
use super::discovery::handle_path_request;
use super::entropy::{ephemeral_seed, next_iv};
use super::facts::{LinkDirection, LinkRemoteFact};
use super::inbound::{
    Accepted, AcceptedResource, Admission, LINK_REQUEST_CACHE, LINK_REQUEST_CACHE_TTL,
};
use super::interface::InterfaceId;
use super::mtu::link_request_mtu;
use super::registration::RegistrationKind;
use super::reliable_driver::register_reliable_stream;
use super::resource_session::register_resource_session;
use super::shared::{LinkKind, Shared};
use super::single::deliver_single;
use super::stream::{StreamFault, register_stream};
use super::transit::{
    LINK_TRANSPORT_TTL, carriage, count_carriage_off, count_refusal, forward, forward_on,
    forward_reverse_proof_on,
};
use super::watchdog::note_link_inbound;

#[cfg(test)]
pub(super) fn route(shared: &Arc<Shared>, iface: InterfaceId, pkt: Packet) {
    dispatch(shared, iface, pkt, false);
}

pub(super) fn dispatch(
    shared: &Arc<Shared>,
    iface: InterfaceId,
    pkt: Packet,
    ingress_limited: bool,
) {
    let pkt = shared.local_ingress(iface, pkt);
    if pkt.packet_type != PacketType::Announce
        && ((pkt.header_type == crate::packet::HeaderType::Type2
            && pkt.transport != Some(shared.identity.public().hash()))
            || (matches!(
                pkt.destination_type,
                DestinationType::Plain | DestinationType::Group
            ) && pkt.hops > 1))
    {
        shared
            .routing_stats
            .filtered_packets
            .fetch_add(1, Ordering::Relaxed);
        return;
    }
    if shared.tunnel_intercept(iface, &pkt) {
        return;
    }
    if pkt.packet_type == PacketType::LinkRequest && shared.stamp_policy().enforce {
        let local = shared
            .registered
            .lock()
            .unwrap()
            .iter()
            .any(|r| r.dest == pkt.destination);
        let cost = if local {
            shared.own_link_cost(pkt.destination)
        } else {
            let stamps = shared.network_stamps.lock().unwrap();
            stamps
                .peer_costs
                .get(&pkt.destination)
                .copied()
                .unwrap_or(stamps.policy.link_cost)
        };
        if !link::request_stamp_valid(&pkt, cost) {
            return;
        }
    }
    if let Some(request) = crate::path::PathRequest::parse(&pkt) {
        let stamps = shared.stamp_policy();
        if stamps.enforce && !request.stamp_valid(stamps.path_cost) {
            return;
        }
        handle_path_request(shared, iface, request, ingress_limited);
        return;
    }
    let policy = shared.routing.lock().unwrap().clone();
    let pkt = if pkt.packet_type == PacketType::Announce {
        pkt
    } else {
        let carriage = carriage(&policy, iface);
        let proves = pkt.packet_type == PacketType::Proof && pkt.context == link::CTX_LRPROOF;
        let admitted = {
            let bridges = shared.link_transport.lock().unwrap();
            admit_crossing(
                &*bridges,
                &pkt.destination,
                iface,
                proves,
                Instant::now(),
                duration_ticks(LINK_TRANSPORT_TTL),
                &carriage,
                |destination| {
                    shared
                        .address_book
                        .lock()
                        .unwrap()
                        .resolve(destination)
                        .map(|peer| link::proof_is_signed_by(&pkt, &peer.identity))
                },
            )
        };
        match admitted {
            Transit::Carry(cross) => {
                let gate = cross_gate(
                    &carriage,
                    pkt.hops,
                    cross.out,
                    || shared.packet_is_new(pkt.context, pkt.hash()),
                    |out| policy.allowed_egress.allows(out),
                );
                if let Err(refusal) = gate {
                    count_refusal(shared, refusal);
                    return;
                }
                let link_id = pkt.destination;
                if forward_on(shared, cross.out, pkt, &policy) {
                    let mut bridges = shared.link_transport.lock().unwrap();
                    let touch = crossed(&mut *bridges, &link_id, Instant::now(), &cross);
                    drop(bridges);
                    match touch {
                        RouteTouch::ProveAlive(destination) => shared.prove_path_alive(destination),
                        RouteTouch::MarkUsed(destination) => shared.mark_path_used(destination),
                    }
                }
                return;
            }
            Transit::Refused(refusal) => {
                count_refusal(shared, refusal);
                return;
            }
            Transit::CarriageOff => {
                count_carriage_off(shared);
                pkt
            }
            Transit::Local => {
                let addressed = pkt.header_type == crate::packet::HeaderType::Type2
                    && pkt.transport == Some(shared.identity.public().hash())
                    && !shared
                        .registered
                        .lock()
                        .unwrap()
                        .iter()
                        .any(|r| r.dest == pkt.destination);
                match forward(shared, iface, pkt, &policy, addressed) {
                    Some(pkt) => pkt,
                    None => return,
                }
            }
        }
    };
    match pkt.packet_type {
        PacketType::Announce => {
            if shared
                .registered
                .lock()
                .unwrap()
                .iter()
                .any(|r| r.dest == pkt.destination)
            {
                return;
            }
            if shared.announce_is_stale_unverified(iface, &pkt) {
                if pkt.transport.is_some() {
                    shared.hear_rebroadcast_copy(&pkt);
                }
                return;
            }
            let decoded = shared.verified_announces.lock().unwrap().decode(&pkt);
            if let Ok(mut a) = decoded {
                if !shared.admit_network_announce(&mut a) {
                    return;
                }
                if pkt.transport.is_some() && !shared.address_book.lock().unwrap().key_conflicts(&a)
                {
                    shared.hear_rebroadcast(a.destination, pkt.hops);
                }
                admit_verified_announce(shared, iface, pkt, a);
            }
        }
        PacketType::LinkRequest => {
            if !shared.is_running() {
                return;
            }
            let dest = pkt.destination;
            let kind = shared
                .registered
                .lock()
                .unwrap()
                .iter()
                .find(|r| r.dest == dest)
                .map(|r| r.kind);
            if let Some(kind) = kind {
                let request_link_id = link::link_id(&pkt).ok();
                if let Some(link_id) = request_link_id {
                    let cached = {
                        let mut cache = shared.inbound_link_proofs.lock().unwrap();
                        cache.retain(|_, (_, at)| at.elapsed() < LINK_REQUEST_CACHE_TTL);
                        cache.get(&link_id).map(|(proof, _)| proof.clone())
                    };
                    if let Some(proof) = cached {
                        shared.send_on(iface, proof);
                        return;
                    }
                }
                let admission = shared.inbound.lock().unwrap().admission(dest);
                if matches!(admission, Admission::Refuse) {
                    shared
                        .routing_stats
                        .inbound_links_refused
                        .fetch_add(1, Ordering::Relaxed);
                    return;
                }
                let ephemeral = ephemeral_seed();
                if let Ok((link, proof)) = link::accept(
                    &pkt,
                    &shared.identity,
                    &ephemeral,
                    LinkTrailer {
                        mode: LinkMode::Aes256Cbc,
                        mtu: link_request_mtu(shared, iface, &pkt),
                    },
                ) {
                    {
                        let mut cache = shared.inbound_link_proofs.lock().unwrap();
                        if cache.len() >= LINK_REQUEST_CACHE {
                            cache.retain(|_, (_, at)| at.elapsed() < LINK_REQUEST_CACHE_TTL);
                        }
                        if cache.len() >= LINK_REQUEST_CACHE
                            && let Some(oldest) = cache
                                .iter()
                                .min_by_key(|(_, (_, at))| *at)
                                .map(|(id, _)| *id)
                        {
                            cache.remove(&oldest);
                        }
                        cache.insert(link.id(), (proof.clone(), Instant::now()));
                    }
                    let link_id = link.id();
                    if let Admission::Evict(stale) = admission {
                        shared.evict_inbound(stale);
                    }
                    shared.inbound.lock().unwrap().admit(link_id, dest);
                    shared.send_on(iface, proof);
                    let liveness = Liveness::responder(shared.link_clock_ms(), pkt.hops);
                    match kind {
                        RegistrationKind::Reliable => {
                            if let Some(stream) = register_reliable_stream(
                                shared,
                                link,
                                iface,
                                liveness,
                                None,
                                LinkDirection::Inbound,
                                LinkRemoteFact::default(),
                            ) {
                                shared.inbound.lock().unwrap().queued(dest);
                                let _ = shared.reliable_accepted_tx.send(Accepted {
                                    stream,
                                    destination: dest,
                                    interface: iface,
                                });
                            }
                        }
                        RegistrationKind::Resource => {
                            if let Some(session) = register_resource_session(
                                shared,
                                link,
                                iface,
                                liveness,
                                LinkDirection::Inbound,
                                LinkRemoteFact::default(),
                            ) {
                                shared.inbound.lock().unwrap().queued(dest);
                                let _ = shared.resource_accepted_tx.send(AcceptedResource {
                                    session,
                                    destination: dest,
                                    interface: iface,
                                });
                            } else {
                                shared.remove_link(link_id);
                            }
                        }
                        RegistrationKind::BestEffort => {
                            if let Some(stream) = register_stream(
                                shared,
                                link,
                                iface,
                                liveness,
                                LinkDirection::Inbound,
                                LinkRemoteFact::default(),
                            ) {
                                shared.inbound.lock().unwrap().queued(dest);
                                let _ = shared.accepted_tx.send(Accepted {
                                    stream,
                                    destination: dest,
                                    interface: iface,
                                });
                            }
                        }
                    }
                }
            }
        }
        PacketType::Proof => {
            if !matches!(pkt.context, link::CTX_LRPROOF | link::CTX_RESOURCE_PRF) {
                match shared.carry_back(&pkt, iface, &policy) {
                    Transit::Carry(back) => {
                        forward_reverse_proof_on(shared, back, pkt, &policy);
                        return;
                    }
                    Transit::Refused(refusal) => {
                        count_refusal(shared, refusal);
                        return;
                    }
                    Transit::CarriageOff => count_carriage_off(shared),
                    Transit::Local => {}
                }
                if shared.conclude_single_receipt(&pkt) {
                    return;
                }
            }
            let proved = {
                let mut pend = shared.pending_links.lock().unwrap();
                let link = pend.get(&pkt.destination).and_then(|p| p.prove(&pkt).ok());
                if link.is_some() {
                    pend.remove(&pkt.destination);
                }
                link
            };
            if let Some(link) = proved {
                if let Some(tx) = shared.pending.lock().unwrap().remove(&pkt.destination) {
                    let _ = tx.send((link, iface));
                }
            } else {
                let packets = {
                    let links = shared.links.lock().unwrap();
                    let entry = links.get(&pkt.destination);
                    if pkt.context == link::CTX_RESOURCE_PRF
                        && entry.is_some_and(|e| e.iface != iface)
                    {
                        shared
                            .routing_stats
                            .filtered_packets
                            .fetch_add(1, Ordering::Relaxed);
                        return;
                    }
                    entry.and_then(|e| match &e.kind {
                        LinkKind::Reliable { packets } | LinkKind::Resource { packets } => {
                            Some(packets.clone())
                        }
                        LinkKind::BestEffort { .. } => None,
                    })
                };
                note_link_inbound(shared, &pkt);
                if let Some(packets) = packets {
                    shared.queue_link_packet(&packets, pkt);
                }
            }
        }
        PacketType::Data => {
            let (link, raw, best) = {
                let links = shared.links.lock().unwrap();
                match links.get(&pkt.destination) {
                    Some(e) if e.iface != iface => {
                        shared
                            .routing_stats
                            .filtered_packets
                            .fetch_add(1, Ordering::Relaxed);
                        return;
                    }
                    Some(e) => match &e.kind {
                        LinkKind::Reliable { packets } | LinkKind::Resource { packets } => {
                            (Some(e.link.clone()), Some(packets.clone()), None)
                        }
                        LinkKind::BestEffort { inbound, fault } => (
                            Some(e.link.clone()),
                            None,
                            Some((inbound.clone(), Arc::clone(fault), e.iface)),
                        ),
                    },
                    None => (None, None, None),
                }
            };
            if raw.is_some() || best.is_some() {
                let admission = shared.link_packets.lock().unwrap().admit(&pkt);
                let dropped = match admission {
                    LinkPacketAdmission::New => None,
                    LinkPacketAdmission::OwnEcho => Some(&shared.routing_stats.own_echo_dropped),
                    LinkPacketAdmission::Duplicate => Some(&shared.routing_stats.duplicate_dropped),
                };
                if let Some(counter) = dropped {
                    counter.fetch_add(1, Ordering::Relaxed);
                    return;
                }
                if note_link_inbound(shared, &pkt) {
                    if let Some(link) = &link {
                        shared.note_inbound_traffic(link, &pkt);
                    }
                    return;
                }
                if pkt.context == link::CTX_CACHE_REQUEST {
                    if let Some(proof) = shared.resend_resource_proof(pkt.destination, |proof| {
                        proof.full_hash()[..] == pkt.payload[..]
                    }) {
                        shared.send_on(iface, proof);
                    }
                    return;
                }
                if pkt.context == link::CTX_RESOURCE_ADV
                    && let Some(proof) = shared.proof_for_advertisement(pkt.destination, &pkt)
                {
                    shared.send_on(iface, proof);
                    return;
                }
            }
            if let Some(link) = &link {
                shared.note_inbound_traffic(link, &pkt);
            }
            if let Some(packets) = raw {
                shared.queue_link_packet(&packets, pkt);
            } else if let (Some(link), Some((inbound, fault, link_iface))) = (link, best) {
                match link.receive(&pkt) {
                    Some(Inbound::Data(bytes)) => {
                        if let Err(mpsc::error::TrySendError::Full(_)) = inbound.try_send(bytes) {
                            shared
                                .routing_stats
                                .link_queue_dropped
                                .fetch_add(1, Ordering::Relaxed);
                            *fault.lock().unwrap() = Some(StreamFault::Overrun);
                            shared.send_on(link_iface, link.close_packet(&next_iv()));
                            shared.remove_link(pkt.destination);
                        }
                    }
                    Some(Inbound::Close) => {
                        shared.remove_link(pkt.destination);
                    }
                    _ => {}
                }
            } else if pkt.destination_type == DestinationType::Single {
                let full = pkt.full_hash();
                if shared.packet_is_new(pkt.context, crate::proof::truncated(&full)) {
                    deliver_single(shared, iface, &pkt, full);
                }
            }
        }
    }
}
