use super::{Action, Actions, InterfaceId, Node};
use crate::address_book::Ingested;
use crate::announce::Announce;
use crate::announce_freshness::{AnnounceFreshnessDecision, AnnounceFreshnessReject};
use crate::packet::{DestinationType, HeaderType, Packet, PacketType};
use crate::path::PathRequest;
use crate::transport::find_live;

impl<const PEERS: usize, const ACTIONS: usize, const LINKS: usize, const ROUTES: usize>
    Node<PEERS, ACTIONS, LINKS, ROUTES>
{
    pub fn ingest(
        &mut self,
        interface: InterfaceId,
        packet: &Packet,
        now: u64,
    ) -> Actions<ACTIONS> {
        let mut actions = Actions::new();
        self.name_interface(interface);

        if packet.ifac {
            self.refused_payloads = self.refused_payloads.saturating_add(1);
            return actions;
        }

        if packet.encoded_len() > self.payload_limits.max_ingress_bytes {
            self.refused_payloads = self.refused_payloads.saturating_add(1);
            return actions;
        }

        if packet.packet_type != PacketType::Announce
            && ((packet.header_type == HeaderType::Type2
                && packet.transport != Some(self.identity.hash()))
                || (matches!(
                    packet.destination_type,
                    DestinationType::Plain | DestinationType::Group
                ) && packet.hops > 1))
        {
            self.count_filtered();
            return actions;
        }

        if let Some(request) = PathRequest::parse(packet) {
            if self.stamp_policy.enforce && !request.stamp_valid(self.stamp_policy.path_cost) {
                self.refuse_stamp();
                return actions;
            }
            self.on_path_request(interface, &request, now, &mut actions);
            return actions;
        }

        if packet.packet_type == PacketType::LinkRequest && self.stamp_policy.enforce {
            let cost = if packet.destination == self.destination() {
                self.stamp_policy.link_cost
            } else {
                self.live_route_slot(packet.destination, now)
                    .and_then(|route| route.link_cost)
                    .unwrap_or(self.stamp_policy.link_cost)
            };
            if !crate::link::request_stamp_valid(packet, cost) {
                self.refuse_stamp();
                return actions;
            }
        }

        self.expire_transport_state(now);
        if packet.packet_type != PacketType::Announce
            && (self.forward_bridged_packet(interface, packet, now, &mut actions)
                || self.forward_transport_packet(interface, packet, now, &mut actions))
        {
            return actions;
        }
        if packet.packet_type == PacketType::Proof
            && self.forward_reverse_proof(interface, packet, now, &mut actions)
        {
            return actions;
        }

        match packet.packet_type {
            PacketType::Announce => {
                if packet.destination == self.destination() {
                    return actions;
                }
                let enforced = if self.stamp_policy.enforce {
                    match Announce::decode(packet) {
                        Ok(announce)
                            if announce.stamp_valid(self.stamp_policy.destination_cost) =>
                        {
                            Some(announce)
                        }
                        _ => {
                            self.refuse_stamp();
                            return actions;
                        }
                    }
                } else {
                    None
                };
                let Some(candidate) = crate::announce::unverified_candidate(packet) else {
                    return actions;
                };
                let route_live = self.live_route_slot(candidate.destination, now).is_some();
                let accepted = match self.freshness.evaluate(candidate, route_live) {
                    AnnounceFreshnessDecision::Accept(accepted) => accepted,
                    AnnounceFreshnessDecision::Reject(reject) => {
                        if packet.transport.is_some() {
                            self.hear_rebroadcast_copy(packet, now);
                        }
                        let counters = &mut self.transport_counters;
                        let counter = match reject {
                            AnnounceFreshnessReject::Replay => &mut counters.replayed_announces,
                            AnnounceFreshnessReject::StaleTimebase => &mut counters.stale_announces,
                        };
                        *counter = counter.saturating_add(1);
                        return actions;
                    }
                };
                if let Ok(mut announce) = enforced.map_or_else(|| Announce::decode(packet), Ok) {
                    if !announce.apply_stamp_policy(
                        self.stamp_policy.destination_cost,
                        self.stamp_policy.enforce,
                    ) {
                        self.refuse_stamp();
                        return actions;
                    }
                    if self.book.key_conflicts(&announce) {
                        self.transport_counters.key_mismatch_announces = self
                            .transport_counters
                            .key_mismatch_announces
                            .saturating_add(1);
                        return actions;
                    }
                    if packet.transport.is_some() {
                        self.hear_rebroadcast(announce.destination, packet.hops, now);
                    }

                    let route_ttl = self.transport.route_ttl;
                    let routes = &self.routes;
                    let admitted = self.book.ingest_at(&announce, now, |destination| {
                        find_live(routes, &destination, |route| {
                            route.live(now, &super::routes::lifetimes(route_ttl))
                        })
                        .is_some()
                    }) != Ingested::Refused;
                    if !admitted {
                        self.refused_peers = self.refused_peers.saturating_add(1);
                    }

                    let record = self.freshness.record_accepted(candidate, accepted);
                    if let Some(evicted) = record.evicted_destination {
                        self.routes.retain(|route| route.key != evicted);
                        self.transport_counters.evicted_freshness_rows = self
                            .transport_counters
                            .evicted_freshness_rows
                            .saturating_add(1);
                    }
                    self.transport_counters.evicted_freshness_blobs = self
                        .transport_counters
                        .evicted_freshness_blobs
                        .saturating_add(u16::from(record.evicted_blob.is_some()));

                    self.learn_route(
                        announce.destination,
                        interface,
                        packet.hops,
                        packet.transport,
                        now,
                    );
                    if let Some(route) = self
                        .routes
                        .iter_mut()
                        .find(|route| route.key == announce.destination)
                    {
                        route.link_cost = announce.network_stamp.map(|stamp| stamp.link_cost);
                    }
                    if admitted {
                        actions.push(Action::Learned {
                            destination: announce.destination,
                        });
                    }
                    self.relay_announce(interface, packet, candidate.blob.timebase(), now);
                }
            }
            PacketType::LinkRequest => self.on_link_request(interface, packet, now, &mut actions),
            PacketType::Proof => self.on_proof(interface, packet, now, &mut actions),
            PacketType::Data => self.on_link_data(interface, packet, now, &mut actions),
        }

        actions
    }

    pub(super) fn count_filtered(&mut self) {
        self.transport_counters.filtered_packets =
            self.transport_counters.filtered_packets.saturating_add(1);
    }

    fn on_path_request(
        &mut self,
        interface: InterfaceId,
        request: &PathRequest,
        now: u64,
        actions: &mut Actions<ACTIONS>,
    ) {
        let fresh = request
            .unique_tag()
            .is_some_and(|tag| self.path_request_tags.insert(tag, now));
        if !fresh {
            self.count_filtered();
            return;
        }
        if request.target != self.destination() {
            return;
        }
        let Some(blob) = self.announced_blob else {
            return;
        };
        match self.try_announce(&blob, None) {
            Ok(mut packet) => {
                packet.context = crate::path::CTX_PATH_RESPONSE;
                actions.push(Action::Send { interface, packet });
            }
            Err(_) => self.refused_payloads = self.refused_payloads.saturating_add(1),
        }
    }
}
