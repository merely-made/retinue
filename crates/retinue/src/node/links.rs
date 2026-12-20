use alloc::vec::Vec;

use super::tables::{derived_iv, is_deduplicated_link_context, is_resource_context, remember_hash};
use super::{Action, Actions, InterfaceId, MIN_LOGICAL_MTU, Node, link_request_timeout};
use crate::hash::AddressHash;
use crate::link::{self, Inbound, LinkMode, LinkTrailer, PendingLink};
use crate::link_liveness::{self, Due, Liveness};
use crate::packet::Packet;

impl<const PEERS: usize, const ACTIONS: usize, const LINKS: usize, const ROUTES: usize>
    Node<PEERS, ACTIONS, LINKS, ROUTES>
{
    pub fn open_link(
        &mut self,
        destination: AddressHash,
        interface: InterfaceId,
        ephemeral_seed: &[u8; 64],
        now: u64,
    ) -> Option<Actions<ACTIONS>> {
        self.open_link_cancellable(destination, interface, ephemeral_seed, now, || false)
    }

    pub fn open_link_cancellable(
        &mut self,
        destination: AddressHash,
        interface: InterfaceId,
        ephemeral_seed: &[u8; 64],
        now: u64,
        should_cancel: impl FnMut() -> bool,
    ) -> Option<Actions<ACTIONS>> {
        let peer = self.book.resolve(destination)?.identity;
        let mut actions = Actions::new();
        for link_id in self.expire_link_requests(now) {
            actions.push(Action::LinkRequestTimedOut { link_id });
        }
        if self.pending.is_full() {
            debug_assert!(actions.is_empty());
            self.refused_links = self.refused_links.saturating_add(1);
            return None;
        }

        let stamped_seed = self.link_seed(destination, ephemeral_seed, now, should_cancel)?;
        let (attempt, mut request) = PendingLink::open(
            destination,
            peer,
            &stamped_seed,
            LinkTrailer {
                mode: LinkMode::Aes256Cbc,
                mtu: self.logical_mtu,
            },
        );
        let hop = self.next_hop(destination, now);
        let via = hop.and_then(|hop| hop.via);
        request.address_via(via);
        if hop.is_some() {
            self.mark_route_used(destination, now);
        }
        let deadline = now
            .saturating_add(link_request_timeout(hop.map_or(0, |hop| hop.hops)))
            .saturating_add(self.first_hop_airtime(interface));
        let _ = self.pending.push((attempt, destination, deadline, now));

        actions.push(Action::Send {
            interface,
            packet: request,
        });
        Some(actions)
    }

    pub fn send(
        &mut self,
        link_id: AddressHash,
        interface: InterfaceId,
        payload: &[u8],
        iv: &[u8; crate::token::IV_LEN],
    ) -> Option<Actions<ACTIONS>> {
        if payload.len() > self.payload_limits.max_link_payload {
            return None;
        }
        let (link, _, _) = self.links.iter().find(|(l, _, _)| l.id() == link_id)?;
        let padded = payload
            .len()
            .checked_div(16)?
            .checked_add(1)?
            .checked_mul(16)?;
        let encoded = padded
            .checked_add(crate::token::TOKEN_OVERHEAD)?
            .checked_add(crate::packet::HEADER_MIN_LEN)?;
        let budget = link.mtu().min(self.logical_mtu) as usize;
        if encoded > budget {
            return None;
        }
        let packet = link.data_packet(payload, iv);
        if packet.encoded_len() > budget {
            return None;
        }
        self.remember_sent_link_data(packet.hash());
        let mut actions = Actions::new();
        actions.push(Action::Send { interface, packet });
        Some(actions)
    }

    fn remember_sent_link_data(&mut self, hash: AddressHash) {
        remember_hash(&mut self.sent_link_data, hash);
    }

    pub(super) fn on_link_request(
        &mut self,
        interface: InterfaceId,
        packet: &Packet,
        now: u64,
        actions: &mut Actions<ACTIONS>,
    ) {
        if packet.destination != self.destination() {
            return;
        }
        let Ok(id) = link::link_id(packet) else {
            return;
        };

        if let Some((_, proof, _)) = self.links.iter().find(|(link, _, _)| link.id() == id) {
            actions.push(Action::Send {
                interface,
                packet: proof.clone(),
            });
            return;
        }

        if self.links.is_full() {
            self.refused_links = self.refused_links.saturating_add(1);
            return;
        }

        let seed = self.responder_seed(&id);
        let asked = match link::request_trailer(packet).ok().flatten() {
            Some(LinkTrailer { mtu: 0, .. }) | None => crate::packet::MTU as u32,
            Some(trailer) => trailer.mtu.max(MIN_LOGICAL_MTU),
        };
        let offered = LinkTrailer {
            mode: LinkMode::Aes256Cbc,
            mtu: asked.min(self.logical_mtu),
        };
        if let Ok((link, proof)) = link::accept(packet, &self.identity, &seed, offered) {
            let link_id = link.id();
            let _ = self
                .links
                .push((link, proof.clone(), Liveness::responder(now, packet.hops)));
            self.bind_link_interface(link_id, interface);
            actions.push(Action::Send {
                interface,
                packet: proof,
            });
            actions.push(Action::LinkUp { link_id });
        }
    }

    pub(super) fn on_proof(
        &mut self,
        interface: InterfaceId,
        packet: &Packet,
        now: u64,
        actions: &mut Actions<ACTIONS>,
    ) {
        if packet.context == link::CTX_RESOURCE_PRF {
            let link_id = packet.destination;
            if self.on_link_interface(link_id, interface)
                && self.senders.iter().any(|(id, _, _)| *id == link_id)
                && let Some(index) = self
                    .links
                    .iter()
                    .position(|(link, _, _)| link.id() == link_id)
            {
                self.links[index].2.on_inbound(now);
                self.on_resource(interface, link_id, index, packet, now, actions);
            }
            return;
        }
        let Some((index, link)) = self
            .pending
            .iter()
            .enumerate()
            .find_map(|(index, (attempt, _, _, _))| Some((index, attempt.prove(packet).ok()?)))
        else {
            return;
        };
        let (_, destination, _, opened) = self.pending.swap_remove(index);
        if self.links.is_full() {
            self.refused_links = self.refused_links.saturating_add(1);
            return;
        }
        let link_id = link.id();
        let rtt = now.saturating_sub(opened);
        let seed = self.identity.to_secret_bytes();
        let iv = derived_iv(&seed, link_id, &mut self.iv_counter);
        let rtt_packet = link.rtt_packet(link_liveness::rtt_seconds(rtt), &iv);
        let _ = self
            .links
            .push((link, packet.clone(), Liveness::initiator(rtt, now)));
        self.bind_link_interface(link_id, interface);
        self.prove_route_alive(destination, now);
        actions.push(Action::LinkUp { link_id });
        actions.push(Action::Send {
            interface,
            packet: rtt_packet,
        });
    }

    pub(super) fn on_link_data(
        &mut self,
        interface: InterfaceId,
        packet: &Packet,
        now: u64,
        actions: &mut Actions<ACTIONS>,
    ) {
        let link_id = packet.destination;
        let Some(index) = self
            .links
            .iter()
            .position(|(link, _, _)| link.id() == link_id)
        else {
            return;
        };
        if !self.on_link_interface(link_id, interface) {
            return;
        }

        let hash = packet.hash();
        if self.sent_link_data.contains(&hash) {
            self.transport_counters.own_echo_dropped =
                self.transport_counters.own_echo_dropped.saturating_add(1);
            return;
        }

        if packet.context == link::CTX_CACHE_REQUEST {
            if let Some(proof) =
                self.resend_kept_proof(link_id, |proof| packet.payload[..] == proof.full_hash()[..])
            {
                actions.push(Action::Send {
                    interface,
                    packet: proof,
                });
            }
            return;
        }

        if is_deduplicated_link_context(packet.context) {
            if self.received_link_data.contains(&hash) {
                self.transport_counters.duplicate_dropped =
                    self.transport_counters.duplicate_dropped.saturating_add(1);
                return;
            }
            remember_hash(&mut self.received_link_data, hash);
        }

        if packet.context == link::CTX_KEEPALIVE {
            if self.links[index].2.on_keepalive(&packet.payload, now) {
                actions.push(Action::Send {
                    interface,
                    packet: self.links[index]
                        .0
                        .keepalive_packet(link::KEEPALIVE_RESPONSE),
                });
            }
            return;
        }

        self.links[index].2.on_inbound(now);

        if is_resource_context(packet.context) {
            self.on_resource(interface, link_id, index, packet, now, actions);
            return;
        }

        match self.links[index].0.receive(packet) {
            Some(Inbound::Data(payload)) => {
                actions.push(Action::Data { link_id, payload });
            }
            Some(Inbound::Close) => {
                self.drop_link(index, actions);
            }
            Some(Inbound::Rtt) => {
                if let Some(rtt) = link_liveness::read_rtt(&self.links[index].0, packet) {
                    self.links[index].2.on_rtt(rtt, now);
                }
            }
            _ => {}
        }
    }

    pub(super) fn poll_liveness(
        &mut self,
        now: u64,
        interface: InterfaceId,
        actions: &mut Actions<ACTIONS>,
    ) {
        let seed = self.identity.to_secret_bytes();
        let mut index = 0;
        while index < self.links.len() {
            let (link, _, liveness) = &mut self.links[index];
            let packet = match liveness.poll(now) {
                None => {
                    index += 1;
                    continue;
                }
                Some(Due::Keepalive) => {
                    actions.push(Action::Send {
                        interface,
                        packet: link.keepalive_packet(link::KEEPALIVE_REQUEST),
                    });
                    index += 1;
                    continue;
                }
                Some(Due::Teardown) => {
                    let iv = derived_iv(&seed, link.id(), &mut self.iv_counter);
                    Some(link.close_packet(&iv))
                }
                Some(Due::HandshakeTimeout) => None,
            };
            if let Some(packet) = packet {
                actions.push(Action::Send { interface, packet });
            }
            self.expired_links = self.expired_links.saturating_add(1);
            self.drop_link(index, actions);
        }
    }

    fn bind_link_interface(&mut self, link_id: AddressHash, interface: InterfaceId) {
        let links = &self.links;
        self.link_interfaces
            .retain(|(id, _)| *id != link_id && links.iter().any(|(link, _, _)| link.id() == *id));
        let _ = self.link_interfaces.push((link_id, interface));
    }

    fn on_link_interface(&mut self, link_id: AddressHash, interface: InterfaceId) -> bool {
        let bound = self
            .link_interfaces
            .iter()
            .all(|(id, at)| *id != link_id || *at == interface);
        if !bound {
            self.count_filtered();
        }
        bound
    }

    fn drop_link(&mut self, index: usize, actions: &mut Actions<ACTIONS>) {
        let link_id = self.links[index].0.id();
        self.links.swap_remove(index);
        self.receivers.retain(|(id, _, _)| *id != link_id);
        self.senders.retain(|(id, _, _)| *id != link_id);
        self.resource_proofs.retain(|(id, _, _, _)| *id != link_id);
        actions.push(Action::LinkDown { link_id });
    }

    fn responder_seed(&self, link_id: &AddressHash) -> [u8; 64] {
        let secret = self.identity.to_secret_bytes();
        let half = |tag: &[u8]| {
            let mut input = Vec::with_capacity(tag.len() + secret.len() + 16);
            input.extend_from_slice(tag);
            input.extend_from_slice(&secret);
            input.extend_from_slice(link_id.as_slice());
            crate::hash::full_hash(&input)
        };
        let mut seed = [0_u8; 64];
        seed[..32].copy_from_slice(&half(b"retinue/node/responder/a"));
        seed[32..].copy_from_slice(&half(b"retinue/node/responder/b"));
        seed
    }
}
