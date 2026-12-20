use super::tables::derived_iv;
use super::{
    Action, Actions, InterfaceId, LINK_IDLE_TIMEOUT, MIN_LOGICAL_MTU, Node, NodeAnnounceError,
    RESOURCE_PROOF_CACHE_TTL,
};
use crate::announce::{self, AnnounceBlob, RATCHET_LEN};
use crate::packet::Packet;

impl<const PEERS: usize, const ACTIONS: usize, const LINKS: usize, const ROUTES: usize>
    Node<PEERS, ACTIONS, LINKS, ROUTES>
{
    pub fn announce_due(&self, now: u64) -> bool {
        match self.last_announce {
            None => true,
            Some(last) => now.saturating_sub(last) >= self.announce_interval,
        }
    }

    pub fn poll(
        &mut self,
        now: u64,
        interface: InterfaceId,
        blob: Option<&AnnounceBlob>,
    ) -> Actions<ACTIONS> {
        let mut actions = Actions::new();
        self.name_interface(interface);

        self.expire_transport_state(now);

        let expired = self.expire_sessions(now);
        for link_id in expired.links {
            actions.push(Action::LinkDown { link_id });
        }
        for link_id in expired.pending_links {
            actions.push(Action::LinkRequestTimedOut { link_id });
        }
        self.poll_liveness(now, interface, &mut actions);

        if self.announce_due(now)
            && let Some(blob) = blob
        {
            self.last_announce = Some(now);
            match self.try_announce(blob, None) {
                Ok(packet) => {
                    self.announced_blob = Some(*blob);
                    actions.push(Action::Send { interface, packet });
                }
                Err(NodeAnnounceError::StampUnavailable) => {
                    self.last_announce = None;
                    self.refuse_stamp();
                }
                Err(NodeAnnounceError::AppDataTooLarge) => {
                    self.refused_payloads = self.refused_payloads.saturating_add(1);
                }
            }
        }

        let seed = self.identity.to_secret_bytes();
        let mut counter = self.iv_counter;
        let mut index = 0;
        while index < self.receivers.len() {
            let link_id = self.receivers[index].0;
            let mut iv = || derived_iv(&seed, link_id, &mut counter);
            let receiver = &mut self.receivers[index].1;
            for packet in receiver.poll(now, &mut iv) {
                actions.push(Action::Send { interface, packet });
            }
            if receiver.failure().is_some() {
                if let Some(carry) = receiver.carry()
                    && let Some((link, _, _)) =
                        self.links.iter_mut().find(|(l, _, _)| l.id() == link_id)
                {
                    link.set_resource_carry(carry);
                }
                self.receivers.swap_remove(index);
                continue;
            }
            index += 1;
        }
        let mut index = 0;
        while index < self.senders.len() {
            let link_id = self.senders[index].0;
            let mut iv = || derived_iv(&seed, link_id, &mut counter);
            let sender = &mut self.senders[index].1;
            if let Some(packet) = sender.poll(now, &mut iv) {
                actions.push(Action::Send { interface, packet });
            }
            if sender.is_canceled() {
                self.senders.swap_remove(index);
                continue;
            }
            index += 1;
        }
        self.iv_counter = counter;
        self.resource_proofs.retain(|(id, _, at, _)| {
            now.saturating_sub(*at) < RESOURCE_PROOF_CACHE_TTL
                && self.links.iter().any(|(link, _, _)| link.id() == *id)
        });
        self.poll_rebroadcasts(now, &mut actions);

        actions
    }

    pub fn next_deadline(&self) -> Option<u64> {
        let links = self.links.iter().flat_map(|(_, _, liveness)| {
            [
                liveness.next_due(),
                liveness.last_inbound().saturating_add(LINK_IDLE_TIMEOUT),
            ]
        });
        let requests = self.pending.iter().map(|(_, _, deadline, _)| *deadline);
        links
            .chain(requests)
            .chain(self.next_rebroadcast())
            .chain(self.resource_deadline())
            .min()
    }

    pub fn retry_announce(&mut self) {
        self.last_announce = None;
    }

    pub fn try_announce(
        &self,
        blob: &AnnounceBlob,
        ratchet: Option<&[u8; RATCHET_LEN]>,
    ) -> Result<Packet, NodeAnnounceError> {
        let base = MIN_LOGICAL_MTU as usize + if ratchet.is_some() { RATCHET_LEN } else { 0 };
        let extension = if self.stamp_policy.stamp_destinations {
            if !self.local_stamp_valid() {
                return Err(NodeAnnounceError::StampUnavailable);
            }
            crate::network_stamp::ANNOUNCE_EXT_LEN
        } else {
            0
        };
        if base + self.app_data.len() + extension > self.logical_mtu as usize {
            return Err(NodeAnnounceError::AppDataTooLarge);
        }
        Ok(self.announce(blob, ratchet))
    }

    pub fn announce(&self, blob: &AnnounceBlob, ratchet: Option<&[u8; RATCHET_LEN]>) -> Packet {
        if self.stamp_policy.stamp_destinations
            && let Some(stamp) = self.destination_stamp
        {
            return announce::build_stamped(
                &self.identity,
                self.name_hash,
                blob,
                ratchet,
                &self.app_data,
                crate::network_stamp::NetworkStamp {
                    stamp,
                    link_cost: self.stamp_policy.link_cost,
                },
            );
        }
        announce::build(
            &self.identity,
            self.name_hash,
            blob,
            ratchet,
            &self.app_data,
        )
    }
}
