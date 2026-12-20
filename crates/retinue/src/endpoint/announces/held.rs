use crate::announce::Announce;
use crate::endpoint::interface::InterfaceId;
use crate::packet::Packet;
use alloc::vec::Vec;
use std::collections::HashMap;

pub(in crate::endpoint) struct HeldAnnounce {
    pub(in crate::endpoint) interface: InterfaceId,
    pub(in crate::endpoint) packet: Packet,
    pub(in crate::endpoint) announce: Announce,
}

pub(super) const HELD_SHARES: usize = 8;

#[derive(Default)]
pub(in crate::endpoint) struct HeldAnnounces {
    by_iface: HashMap<InterfaceId, Vec<HeldAnnounce>>,
    total: usize,
}

impl HeldAnnounces {
    pub(in crate::endpoint) fn hold(
        &mut self,
        held: HeldAnnounce,
        capacity: usize,
        ceiling: usize,
    ) -> bool {
        let iface = held.interface;
        let queue = self.by_iface.entry(iface).or_default();
        let destination = held.announce.destination;
        if let Some(existing) = queue
            .iter_mut()
            .find(|existing| existing.announce.destination == destination)
        {
            *existing = held;
            return true;
        }
        if queue.len() < capacity && self.total < ceiling {
            queue.push(held);
            self.total += 1;
            return true;
        }
        if queue.is_empty() {
            self.by_iface.remove(&iface);
        }
        false
    }

    pub(in crate::endpoint) fn held(&self, iface: InterfaceId) -> usize {
        self.by_iface.get(&iface).map_or(0, Vec::len)
    }

    pub(in crate::endpoint) fn take_nearest(&mut self, iface: InterfaceId) -> Option<HeldAnnounce> {
        let queue = self.by_iface.get_mut(&iface)?;
        let (index, _) = queue
            .iter()
            .enumerate()
            .min_by_key(|(_, held)| held.packet.hops)?;
        let held = queue.remove(index);
        if queue.is_empty() {
            self.by_iface.remove(&iface);
        }
        self.total -= 1;
        Some(held)
    }

    pub(in crate::endpoint) fn purge(&mut self, iface: InterfaceId) {
        if let Some(queue) = self.by_iface.remove(&iface) {
            self.total -= queue.len();
        }
    }
}
