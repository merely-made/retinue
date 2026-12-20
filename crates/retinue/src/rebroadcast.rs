use alloc::vec::Vec;

use heapless::Vec as BoundedVec;

use crate::hash::AddressHash;
use crate::node::{
    ANNOUNCE_CAP_PERCENT, FIRST_HOP_ALLOWANCE_BITS, InterfaceId, KNOWN_INTERFACES,
    LOCAL_REBROADCASTS_MAX, QUEUED_ANNOUNCE_LIFE, REBROADCAST_GRACE, REBROADCAST_WINDOW,
};
use crate::packet::Packet;

const TRANSMISSIONS: u8 = 2;

#[derive(Debug, Clone)]
pub(crate) struct Rebroadcast {
    pub(crate) destination: AddressHash,
    pub(crate) packet: Packet,
    pub(crate) interface: InterfaceId,
    pub(crate) emitted: u64,
    pub(crate) answer: Option<InterfaceId>,
}

pub(crate) type Owed = BoundedVec<InterfaceId, KNOWN_INTERFACES>;

#[derive(Debug)]
struct Entry {
    rebroadcast: Rebroadcast,
    due: u64,
    sent: u8,
    heard: u8,
    owed: Option<(Owed, u64)>,
}

#[derive(Debug)]
pub(crate) struct Rebroadcasts {
    entries: Vec<Entry>,
    held: Vec<Entry>,
    capacity: usize,
}

impl Rebroadcasts {
    pub(crate) const fn new(capacity: usize) -> Self {
        Self {
            entries: Vec::new(),
            held: Vec::new(),
            capacity,
        }
    }

    pub(crate) fn schedule(&mut self, rebroadcast: Rebroadcast, now: u64, delay: u64) -> bool {
        let mut entry = Entry {
            rebroadcast,
            due: now.saturating_add(delay),
            sent: 0,
            heard: 0,
            owed: None,
        };
        let destination = entry.rebroadcast.destination;
        let Some(existing) = self.find(destination) else {
            return self.insert(entry);
        };
        if self.entries[existing].rebroadcast.answer.is_none() {
            let sent = self.entries[existing].sent;
            entry.sent = if sent < TRANSMISSIONS { sent } else { 0 };
            self.entries[existing] = entry;
            return true;
        }
        match self.held.iter().position(|held| {
            held.rebroadcast.destination == destination && held.rebroadcast.answer.is_none()
        }) {
            Some(relay) => {
                entry.sent = self.held[relay].sent;
                self.held[relay] = entry;
            }
            None if self.held.len() >= self.capacity => return false,
            None => self.held.insert(0, entry),
        }
        true
    }

    #[cfg_attr(
        not(feature = "tokio"),
        allow(dead_code, reason = "used by the endpoint")
    )]
    pub(crate) fn answer(&mut self, rebroadcast: Rebroadcast, now: u64, delay: u64) -> bool {
        let entry = Entry {
            rebroadcast,
            due: now.saturating_add(delay),
            sent: TRANSMISSIONS - 1,
            heard: 0,
            owed: None,
        };
        let Some(existing) = self.find(entry.rebroadcast.destination) else {
            return self.insert(entry);
        };
        let superseded = self.entries[existing].rebroadcast.answer == entry.rebroadcast.answer;
        if !superseded && self.held.len() >= self.capacity {
            return false;
        }
        let old = core::mem::replace(&mut self.entries[existing], entry);
        if !superseded {
            self.held.push(old);
        }
        true
    }

    fn insert(&mut self, entry: Entry) -> bool {
        if self.entries.len() >= self.capacity {
            let Some(index) = self
                .entries
                .iter()
                .enumerate()
                .filter(|(_, entry)| entry.sent > 0)
                .min_by_key(|(_, entry)| entry.due)
                .map(|(index, _)| index)
            else {
                return false;
            };
            let evicted = self.entries.swap_remove(index).rebroadcast.destination;
            self.held
                .retain(|held| held.rebroadcast.destination != evicted);
        }
        self.entries.push(entry);
        true
    }

    fn remove(&mut self, index: usize) -> Entry {
        let entry = self.entries.swap_remove(index);
        let destination = entry.rebroadcast.destination;
        if let Some(held) = self
            .held
            .iter()
            .rposition(|held| held.rebroadcast.destination == destination)
        {
            let held = self.held.remove(held);
            self.entries.push(held);
        }
        entry
    }

    pub(crate) fn heard(&mut self, destination: AddressHash, hops: u8, now: u64) -> bool {
        let Some(index) = self.find(destination) else {
            return false;
        };
        let entry = &mut self.entries[index];
        let ours = entry.rebroadcast.packet.hops;
        let mut done = false;
        if hops == ours {
            entry.heard = entry.heard.saturating_add(1);
            done = entry.sent > 0 && entry.heard >= LOCAL_REBROADCASTS_MAX;
        }
        if u16::from(hops) == u16::from(ours) + 1 && entry.sent > 0 && now < entry.due {
            done = true;
        }
        if done {
            self.remove(index);
        }
        done
    }

    pub(crate) fn heard_copy(&mut self, packet: &Packet, now: u64) -> bool {
        let Some(index) = self.find(packet.destination) else {
            return false;
        };
        let held = &self.entries[index].rebroadcast.packet;
        if held.destination_type != packet.destination_type
            || held.context_flag != packet.context_flag
            || held.payload != packet.payload
        {
            return false;
        }
        self.heard(packet.destination, packet.hops, now)
    }

    pub(crate) fn pop_due(&mut self, now: u64) -> Option<Rebroadcast> {
        let index = self
            .entries
            .iter()
            .enumerate()
            .filter(|(_, entry)| entry.due <= now && entry.sent < TRANSMISSIONS)
            .min_by_key(|(_, entry)| entry.due)
            .map(|(index, _)| index)?;
        let entry = &mut self.entries[index];
        entry.owed = None;
        entry.sent += 1;
        entry.due = now
            .saturating_add(REBROADCAST_GRACE)
            .saturating_add(REBROADCAST_WINDOW);
        if entry.sent >= TRANSMISSIONS {
            Some(self.remove(index).rebroadcast)
        } else {
            Some(entry.rebroadcast.clone())
        }
    }

    pub(crate) fn owe(&mut self, rebroadcast: Rebroadcast, interfaces: Owed, now: u64) {
        let owed = Some((interfaces, now));
        if let Some(index) = self.find(rebroadcast.destination) {
            self.entries[index].owed = owed;
        } else if self.entries.len() < self.capacity {
            self.entries.push(Entry {
                rebroadcast,
                due: now,
                sent: TRANSMISSIONS,
                heard: 0,
                owed,
            });
        }
    }

    pub(crate) fn take_owed(&mut self) -> Option<(Rebroadcast, Owed)> {
        let index = self
            .entries
            .iter()
            .enumerate()
            .filter_map(|(index, entry)| entry.owed.as_ref().map(|(_, at)| (index, *at)))
            .min_by_key(|(_, at)| *at)
            .map(|(index, _)| index)?;
        let (owed, _) = self.entries[index].owed.take()?;
        let rebroadcast = if self.entries[index].sent >= TRANSMISSIONS {
            self.remove(index).rebroadcast
        } else {
            self.entries[index].rebroadcast.clone()
        };
        Some((rebroadcast, owed))
    }

    pub(crate) fn next_due(&self) -> Option<u64> {
        self.entries
            .iter()
            .map(|entry| match entry.owed {
                Some((_, at)) => at.min(entry.due),
                None => entry.due,
            })
            .min()
    }

    #[cfg_attr(
        not(feature = "tokio"),
        allow(dead_code, reason = "used by the endpoint")
    )]
    pub(crate) fn forget_interface(&mut self, iface: InterfaceId) {
        let keep = |entry: &Entry| {
            entry.rebroadcast.interface != iface && entry.rebroadcast.answer != Some(iface)
        };
        self.held.retain(keep);
        for entry in &mut self.entries {
            if let Some((owed, _)) = &mut entry.owed {
                owed.retain(|id| *id != iface);
                if owed.is_empty() {
                    entry.owed = None;
                }
            }
        }
        let mut index = 0;
        while index < self.entries.len() {
            let entry = &self.entries[index];
            if keep(entry) && (entry.sent < TRANSMISSIONS || entry.owed.is_some()) {
                index += 1;
            } else {
                self.remove(index);
            }
        }
    }

    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.entries.len()
    }

    #[cfg(test)]
    pub(crate) fn contains(&self, destination: AddressHash) -> bool {
        self.find(destination).is_some()
    }

    fn find(&self, destination: AddressHash) -> Option<usize> {
        self.entries
            .iter()
            .position(|entry| entry.rebroadcast.destination == destination)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct CapRate {
    mtu_ms: u64,
    per: u64,
    percent: u64,
}

impl CapRate {
    pub(crate) const fn from_airtime(mtu_ms: u64, percent: u64) -> Self {
        Self {
            mtu_ms,
            per: 1,
            percent,
        }
    }

    #[cfg_attr(
        not(feature = "tokio"),
        allow(dead_code, reason = "used by the endpoint")
    )]
    pub(crate) const fn from_bitrate(bps: u64, percent: u64) -> Self {
        Self {
            mtu_ms: FIRST_HOP_ALLOWANCE_BITS * 1_000,
            per: bps,
            percent,
        }
    }

    pub(crate) const fn new(mtu_ms: u64) -> Self {
        Self::from_airtime(mtu_ms, ANNOUNCE_CAP_PERCENT)
    }
}

pub(crate) fn cap_wait(len: usize, rate: CapRate) -> u64 {
    let num = len as u128 * 100 * u128::from(rate.mtu_ms);
    let den = 500 * u128::from(rate.percent.max(1)) * u128::from(rate.per.max(1));
    u64::try_from(num.div_ceil(den)).unwrap_or(u64::MAX)
}

#[derive(Debug)]
pub(crate) enum Offer {
    Send(Packet),
    Queued,
    Dropped,
}

#[derive(Debug)]
struct Queued {
    rebroadcast: Rebroadcast,
    at: u64,
}

#[derive(Debug)]
pub(crate) struct AnnounceCap {
    allowed_at: u64,
    queue: Vec<Queued>,
    capacity: usize,
}

impl AnnounceCap {
    pub(crate) const fn new(capacity: usize) -> Self {
        Self {
            allowed_at: 0,
            queue: Vec::new(),
            capacity,
        }
    }

    pub(crate) fn offer(&mut self, rebroadcast: Rebroadcast, now: u64, rate: CapRate) -> Offer {
        if self.queue.is_empty() && now >= self.allowed_at {
            self.allowed_at = now.saturating_add(cap_wait(rebroadcast.packet.encoded_len(), rate));
            return Offer::Send(rebroadcast.packet);
        }
        if let Some(queued) = self
            .queue
            .iter_mut()
            .find(|queued| queued.rebroadcast.destination == rebroadcast.destination)
        {
            if rebroadcast.emitted > queued.rebroadcast.emitted {
                *queued = Queued {
                    rebroadcast,
                    at: now,
                };
            }
            return Offer::Queued;
        }
        if self.queue.len() >= self.capacity {
            return Offer::Dropped;
        }
        self.queue.push(Queued {
            rebroadcast,
            at: now,
        });
        Offer::Queued
    }

    pub(crate) fn pop_due(&mut self, now: u64, rate: CapRate) -> Option<Packet> {
        if now < self.allowed_at {
            return None;
        }
        self.queue
            .retain(|queued| now <= queued.at.saturating_add(QUEUED_ANNOUNCE_LIFE));
        let index = self
            .queue
            .iter()
            .enumerate()
            .min_by_key(|(_, queued)| (queued.rebroadcast.packet.hops, queued.at))
            .map(|(index, _)| index)?;
        let packet = self.queue.remove(index).rebroadcast.packet;
        self.allowed_at = now.saturating_add(cap_wait(packet.encoded_len(), rate));
        Some(packet)
    }

    pub(crate) fn next_due(&self) -> Option<u64> {
        (!self.queue.is_empty()).then_some(self.allowed_at)
    }

    pub(crate) fn forget_interface(&mut self, iface: InterfaceId) {
        self.queue.retain(|queued| {
            queued.rebroadcast.interface != iface && queued.rebroadcast.answer != Some(iface)
        });
    }

    #[cfg_attr(
        not(feature = "tokio"),
        allow(dead_code, reason = "used by the endpoint")
    )]
    pub(crate) fn admit_path_request(&mut self, len: usize, now: u64, rate: CapRate) -> bool {
        if !self.queue.is_empty() || now < self.allowed_at {
            return false;
        }
        self.allowed_at = now.saturating_add(cap_wait(len, rate));
        true
    }

    pub(crate) fn idle(&self, now: u64) -> bool {
        self.queue.is_empty() && now >= self.allowed_at
    }

    #[cfg(test)]
    pub(crate) fn queued(&self) -> usize {
        self.queue.len()
    }
}

#[cfg(test)]
mod tests;
