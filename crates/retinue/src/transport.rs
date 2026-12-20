#![cfg_attr(
    not(feature = "alloc"),
    allow(
        dead_code,
        unused_imports,
        reason = "the drivers that use these tables need alloc"
    )
)]

use crate::hash::AddressHash;

mod array;
mod entries;
mod forward;
#[cfg(feature = "tokio")]
mod map;
mod memory;
mod tables;
#[cfg(test)]
mod tests;

#[cfg(test)]
pub(crate) use array::Position;
pub(crate) use entries::{LinkBridge, ReverseEntry, RouteEntry, RouteLife};
pub(crate) use forward::*;
pub(crate) use memory::{MemoryProfile, TransitMemory};
pub(crate) use tables::*;

pub(crate) type InterfaceId = u32;

pub(crate) trait Tick: Copy + Ord {
    fn millis_since(self, earlier: Self) -> u64;
}

impl Tick for u64 {
    fn millis_since(self, earlier: Self) -> u64 {
        self.saturating_sub(earlier)
    }
}

#[cfg(feature = "tokio")]
impl Tick for std::time::Instant {
    fn millis_since(self, earlier: Self) -> u64 {
        u64::try_from(self.saturating_duration_since(earlier).as_millis()).unwrap_or(u64::MAX)
    }
}

pub(crate) trait Store<V> {
    type Place: Copy;

    fn len(&self) -> usize;
    fn get(&self, key: &AddressHash) -> Option<&V>;
    fn get_mut(&mut self, key: &AddressHash) -> Option<&mut V>;
    fn insert(&mut self, key: AddressHash, value: V) -> Result<Option<V>, V>;
    fn remove(&mut self, key: &AddressHash) -> Option<(V, Self::Place)>;
    fn restore(&mut self, key: AddressHash, value: V, place: Self::Place);
    fn least<R: Ord>(&self, rank: impl FnMut(&V) -> Option<R>) -> Option<AddressHash>;
    fn retain(
        &mut self,
        keep: impl FnMut(&AddressHash, &V) -> bool,
        removed: impl FnMut(AddressHash, V, Self::Place),
    );
    fn sweep(&mut self, dead: impl FnMut(&V) -> bool, removed: impl FnMut(AddressHash, V));
}

pub(crate) trait Slot {
    type Entry;
    fn key(&self) -> AddressHash;
    fn entry(&self) -> &Self::Entry;
    fn entry_mut(&mut self) -> &mut Self::Entry;
    fn new(key: AddressHash, entry: Self::Entry) -> Self;
    fn into_entry(self) -> Self::Entry;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Keyed<E> {
    pub(crate) key: AddressHash,
    pub(crate) entry: E,
}

impl<E> Slot for Keyed<E> {
    type Entry = E;
    fn key(&self) -> AddressHash {
        self.key
    }
    fn entry(&self) -> &E {
        &self.entry
    }
    fn entry_mut(&mut self) -> &mut E {
        &mut self.entry
    }
    fn new(key: AddressHash, entry: E) -> Self {
        Self { key, entry }
    }
    fn into_entry(self) -> E {
        self.entry
    }
}
