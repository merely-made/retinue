use super::tables::derived_iv;
use super::{Action, Actions, InterfaceId, Node, RESOURCE_FALLBACK_RTT};
use crate::hash::AddressHash;
use crate::link;
use crate::link_liveness::Liveness;
use crate::packet::Packet;
use crate::resource::WINDOW_MAX;
use crate::resource_transfer::{
    ResourceKind, ResourceReceiver, SegmentedReceiver, SegmentedSender, Timing,
};

fn timing(liveness: &Liveness) -> Timing {
    Timing {
        rtt: liveness.rtt().unwrap_or(RESOURCE_FALLBACK_RTT),
        floor: 0,
    }
}

impl<const PEERS: usize, const ACTIONS: usize, const LINKS: usize, const ROUTES: usize>
    Node<PEERS, ACTIONS, LINKS, ROUTES>
{
    pub fn publish(
        &mut self,
        link_id: AddressHash,
        interface: InterfaceId,
        data: &[u8],
        random_hash: [u8; crate::resource::RANDOM_HASH_LEN],
        iv: &[u8; crate::token::IV_LEN],
        now: u64,
    ) -> Option<Actions<ACTIONS>> {
        self.start_sender(link_id, interface, data, None, random_hash, iv, now)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn publish_with_metadata(
        &mut self,
        link_id: AddressHash,
        interface: InterfaceId,
        data: &[u8],
        metadata: &[u8],
        random_hash: [u8; crate::resource::RANDOM_HASH_LEN],
        iv: &[u8; crate::token::IV_LEN],
        now: u64,
    ) -> Option<Actions<ACTIONS>> {
        self.start_sender(
            link_id,
            interface,
            data,
            Some(metadata),
            random_hash,
            iv,
            now,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn start_sender(
        &mut self,
        link_id: AddressHash,
        interface: InterfaceId,
        data: &[u8],
        metadata: Option<&[u8]>,
        random_hash: [u8; crate::resource::RANDOM_HASH_LEN],
        iv: &[u8; crate::token::IV_LEN],
        now: u64,
    ) -> Option<Actions<ACTIONS>> {
        let framed = data.len() + metadata.map_or(0, |m| 3 + m.len());
        if framed > self.payload_limits.max_outbound_resource {
            self.refused_payloads = self.refused_payloads.saturating_add(1);
            return None;
        }
        if self.senders.iter().any(|(id, _, _)| *id == link_id) || self.senders.is_full() {
            return None;
        }
        let (link, _, liveness) = self.links.iter().find(|(l, _, _)| l.id() == link_id)?;

        let mut sender = SegmentedSender::new(
            link.clone(),
            data.to_vec(),
            metadata,
            ResourceKind::Data,
            random_hash,
            iv,
        )
        .ok()?
        .with_timing(timing(liveness));
        let advertisement = sender.advertise(now, iv);
        let _ = self.senders.push((link_id, sender, now));

        let mut actions = Actions::new();
        actions.push(Action::Send {
            interface,
            packet: advertisement,
        });
        Some(actions)
    }

    pub fn resource_deadline(&self) -> Option<u64> {
        let receivers = self.receivers.iter().filter_map(|(_, r, _)| r.deadline());
        let senders = self.senders.iter().filter_map(|(_, s, _)| s.deadline());
        receivers.chain(senders).min()
    }

    pub fn set_max_inbound_resource(&mut self, max_size: usize) {
        self.max_inbound_resource = max_size;
    }

    pub fn transfer_active(&self, link_id: AddressHash) -> bool {
        self.receivers.iter().any(|(id, _, _)| *id == link_id)
            || self.senders.iter().any(|(id, _, _)| *id == link_id)
    }

    pub(super) fn on_resource(
        &mut self,
        interface: InterfaceId,
        link_id: AddressHash,
        link_index: usize,
        packet: &Packet,
        now: u64,
        actions: &mut Actions<ACTIONS>,
    ) {
        let seed = self.identity.to_secret_bytes();
        let mut counter = self.iv_counter;
        let mut iv = || derived_iv(&seed, link_id, &mut counter);

        if let Some(pos) = self.senders.iter().position(|(id, _, _)| *id == link_id) {
            let replies = self.senders[pos].1.on_packet(packet, now, &mut iv);
            self.iv_counter = counter;
            self.senders[pos].2 = now;
            let finished = self.senders[pos].1.is_done() || self.senders[pos].1.is_canceled();
            for reply in replies {
                actions.push(Action::Send {
                    interface,
                    packet: reply,
                });
            }
            if finished {
                self.senders.swap_remove(pos);
            }
            return;
        }

        let existing = self.receivers.iter().position(|(id, _, _)| *id == link_id);
        let is_new = existing.is_none();
        let pos = match existing {
            Some(pos) => pos,
            None => {
                if packet.context == link::CTX_RESOURCE_ADV
                    && self
                        .resource_proofs
                        .iter()
                        .any(|(id, _, _, _)| *id == link_id)
                    && let Some(advertised) = self.links[link_index]
                        .0
                        .decrypt(packet)
                        .ok()
                        .and_then(|plain| crate::resource::Advertisement::parse(&plain).ok())
                    && let Some(proof) = self.resend_kept_proof(link_id, |proof| {
                        crate::resource::parse_proof(&proof.payload)
                            .is_some_and(|(hash, _)| hash[..] == advertised.resource_hash[..])
                    })
                {
                    actions.push(Action::Send {
                        interface,
                        packet: proof,
                    });
                    return;
                }
                if self.receivers.is_full() {
                    self.refused_offers = self.refused_offers.saturating_add(1);
                    if packet.context == link::CTX_RESOURCE_ADV
                        && let Some(reject) = crate::resource_transfer::reject(
                            &self.links[link_index].0,
                            packet,
                            &iv(),
                        )
                    {
                        self.iv_counter = counter;
                        actions.push(Action::Send {
                            interface,
                            packet: reject,
                        });
                    }
                    return;
                }
                let (link, _, liveness) = &self.links[link_index];
                let max_parts = self.payload_limits.max_resource_parts;
                let timing = timing(liveness);
                let segment_link = link.clone();
                let receiver = SegmentedReceiver::new(link.clone(), move || {
                    ResourceReceiver::with_limits(segment_link.clone(), WINDOW_MAX, max_parts)
                        .with_timing(timing)
                })
                .with_max_size(self.max_inbound_resource);
                let _ = self.receivers.push((link_id, receiver, now));
                self.receivers.len() - 1
            }
        };

        let proved = self.receivers[pos].1.segments_proved();
        let replies = self.receivers[pos].1.on_packet(packet, now, &mut iv);
        self.iv_counter = counter;
        self.receivers[pos].2 = now;
        if self.receivers[pos].1.segments_proved() != proved
            && let Some(proof) = self.receivers[pos].1.last_proof()
        {
            self.resource_proofs.retain(|(id, _, _, _)| *id != link_id);
            let _ = self.resource_proofs.push((link_id, proof.clone(), now, 0));
        }

        if is_new && replies.is_empty() && self.receivers[pos].1.data().is_none() {
            self.receivers.swap_remove(pos);
            self.refused_offers = self.refused_offers.saturating_add(1);
            return;
        }

        for reply in replies {
            actions.push(Action::Send {
                interface,
                packet: reply,
            });
        }

        if self.receivers[pos].1.is_complete() {
            if let Some(carry) = self.receivers[pos].1.carry() {
                self.links[link_index].0.set_resource_carry(carry);
            }
            if let Some((data, metadata)) = self.receivers[pos].1.take_payload() {
                actions.push(Action::Resource {
                    link_id,
                    data,
                    metadata,
                });
            }
            self.receivers.swap_remove(pos);
        } else if self.receivers[pos].1.failure().is_some() {
            self.receivers.swap_remove(pos);
            self.refused_offers = self.refused_offers.saturating_add(1);
        } else if self.receivers[pos].1.is_canceled() {
            self.receivers.swap_remove(pos);
        }
    }

    pub(super) fn resend_kept_proof(
        &mut self,
        link_id: AddressHash,
        matches: impl Fn(&Packet) -> bool,
    ) -> Option<Packet> {
        let (_, proof, _, answers) = self
            .resource_proofs
            .iter_mut()
            .find(|(id, proof, _, _)| *id == link_id && matches(proof))?;
        if *answers >= crate::resource_transfer::PROOF_CACHE_ANSWERS {
            return None;
        }
        *answers += 1;
        Some(proof.clone())
    }
}
