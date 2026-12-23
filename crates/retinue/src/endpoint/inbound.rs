use std::collections::HashMap;
use std::io;
use std::sync::atomic::Ordering;
use std::time::Duration;

use crate::hash::AddressHash;
use crate::link::Link;
use crate::packet::Packet;

use super::entropy::next_iv;
use super::interface::InterfaceId;
use super::resource_session::ResourceSession;
use super::runtime::{Endpoint, recv_until_closed};
use super::shared::Shared;
use super::stream::LinkStream;

const ACCEPT_BACKLOG: usize = 64;

pub(super) const LINK_REQUEST_CACHE: usize = 1_024;
pub(super) const LINK_REQUEST_CACHE_TTL: Duration = Duration::from_secs(30);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InboundLinkLimits {
    pub total: usize,
    pub per_destination: usize,
}

impl Default for InboundLinkLimits {
    fn default() -> Self {
        Self {
            total: 256,
            per_destination: 64,
        }
    }
}

#[derive(Default)]
pub(super) struct InboundLinks {
    limits: InboundLinkLimits,
    pub(super) slots: HashMap<AddressHash, InboundSlot>,
    next_order: u64,
    pub(super) backlog: HashMap<AddressHash, usize>,
}

pub(super) struct InboundSlot {
    destination: AddressHash,
    order: u64,
    active: bool,
}

pub(super) enum Admission {
    Admit,
    Evict(AddressHash),
    Refuse,
}

impl InboundLinks {
    pub(super) fn admission(&self, destination: AddressHash) -> Admission {
        if self.backlog.get(&destination).copied().unwrap_or(0) >= ACCEPT_BACKLOG {
            return Admission::Refuse;
        }
        let here = |slot: &InboundSlot| slot.destination == destination;
        let count = self.slots.values().filter(|slot| here(slot)).count();
        let destination_full = count >= self.limits.per_destination;
        if !destination_full && self.slots.len() < self.limits.total {
            return Admission::Admit;
        }
        let oldest_waiting = |same: bool| {
            self.slots
                .iter()
                .filter(|(_, slot)| !slot.active && (!same || here(slot)))
                .min_by_key(|(_, slot)| slot.order)
                .map(|(id, slot)| (*id, here(slot)))
        };
        let victim =
            oldest_waiting(true).or_else(|| oldest_waiting(false).filter(|_| !destination_full));
        match victim {
            Some((id, same))
                if count - usize::from(same) < self.limits.per_destination
                    && self.slots.len() - 1 < self.limits.total =>
            {
                Admission::Evict(id)
            }
            _ => Admission::Refuse,
        }
    }

    pub(super) fn admit(&mut self, id: AddressHash, destination: AddressHash) {
        self.next_order += 1;
        self.slots.insert(
            id,
            InboundSlot {
                destination,
                order: self.next_order,
                active: false,
            },
        );
    }

    pub(super) fn queued(&mut self, destination: AddressHash) {
        *self.backlog.entry(destination).or_default() += 1;
    }

    fn taken(&mut self, destination: AddressHash) {
        if let Some(n) = self.backlog.get_mut(&destination) {
            *n -= 1;
            if *n == 0 {
                self.backlog.remove(&destination);
            }
        }
    }
}

pub struct Accepted {
    pub stream: LinkStream,
    pub destination: AddressHash,
    pub interface: InterfaceId,
}

pub struct AcceptedResource {
    pub session: ResourceSession,
    pub destination: AddressHash,
    pub interface: InterfaceId,
}

impl Shared {
    pub(super) fn note_inbound_traffic(&self, link: &Link, pkt: &Packet) {
        let waiting = self
            .inbound
            .lock()
            .unwrap()
            .slots
            .get(&pkt.destination)
            .is_some_and(|slot| !slot.active);
        if waiting && link.decrypt(pkt).is_ok() {
            let mut inbound = self.inbound.lock().unwrap();
            if let Some(slot) = inbound.slots.get_mut(&pkt.destination) {
                slot.active = true;
            }
        }
    }

    pub(super) fn evict_inbound(&self, id: AddressHash) {
        let entry = self
            .links
            .lock()
            .unwrap()
            .get(&id)
            .map(|e| (e.link.clone(), e.iface));
        if let Some((link, iface)) = entry {
            self.send_on(iface, link.close_packet(&next_iv()));
        }
        self.inbound_link_proofs.lock().unwrap().remove(&id);
        self.remove_link(id);
        self.routing_stats
            .inbound_links_evicted
            .fetch_add(1, Ordering::Relaxed);
    }
}

impl Endpoint {
    pub fn set_inbound_link_limits(&self, limits: InboundLinkLimits) {
        self.shared.inbound.lock().unwrap().limits = limits;
    }

    pub fn inbound_link_limits(&self) -> InboundLinkLimits {
        self.shared.inbound.lock().unwrap().limits
    }

    pub async fn accept(&self) -> io::Result<LinkStream> {
        Ok(self.accept_on_any().await?.stream)
    }

    pub async fn accept_on_any(&self) -> io::Result<Accepted> {
        let accepted = recv_until_closed(&self.shared, async {
            self.accepted_rx.lock().await.recv().await
        })
        .await?;
        self.shared
            .inbound
            .lock()
            .unwrap()
            .taken(accepted.destination);
        Ok(accepted)
    }

    pub async fn accept_reliable(&self) -> io::Result<LinkStream> {
        Ok(self.accept_reliable_on_any().await?.stream)
    }

    pub async fn accept_reliable_on_any(&self) -> io::Result<Accepted> {
        let accepted = recv_until_closed(&self.shared, async {
            self.reliable_accepted_rx.lock().await.recv().await
        })
        .await?;
        self.shared
            .inbound
            .lock()
            .unwrap()
            .taken(accepted.destination);
        Ok(accepted)
    }

    pub async fn accept_resource(&self) -> io::Result<AcceptedResource> {
        let accepted = recv_until_closed(&self.shared, async {
            self.resource_accepted_rx.lock().await.recv().await
        })
        .await?;
        self.shared
            .inbound
            .lock()
            .unwrap()
            .taken(accepted.destination);
        Ok(accepted)
    }
}
