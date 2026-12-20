use super::Tick;
use crate::hash::AddressHash;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct MemoryProfile {
    pub(crate) capacity: usize,
    pub(crate) max_age: Option<u64>,
}

pub(crate) trait Generation: Default {
    fn contains(&self, hash: &AddressHash) -> bool;
    fn add(&mut self, hash: AddressHash);
    fn len(&self) -> usize;
    fn clear(&mut self);
}

impl<const N: usize> Generation for heapless::Vec<AddressHash, N> {
    fn contains(&self, hash: &AddressHash) -> bool {
        self.as_slice().contains(hash)
    }
    fn add(&mut self, hash: AddressHash) {
        let _ = self.push(hash);
    }
    fn len(&self) -> usize {
        self.as_slice().len()
    }
    fn clear(&mut self) {
        heapless::Vec::clear(self);
    }
}

#[cfg(feature = "tokio")]
impl Generation for std::collections::HashSet<AddressHash> {
    fn contains(&self, hash: &AddressHash) -> bool {
        std::collections::HashSet::contains(self, hash)
    }
    fn add(&mut self, hash: AddressHash) {
        self.insert(hash);
    }
    fn len(&self) -> usize {
        std::collections::HashSet::len(self)
    }
    fn clear(&mut self) {
        std::collections::HashSet::clear(self);
    }
}

#[derive(Debug)]
pub(crate) struct TransitMemory<G, T> {
    pub(crate) current: G,
    previous: G,
    started: T,
    profile: MemoryProfile,
}

impl<G: Generation, T: Tick> TransitMemory<G, T> {
    pub(crate) fn new(profile: MemoryProfile, start: T) -> Self {
        Self {
            current: G::default(),
            previous: G::default(),
            started: start,
            profile,
        }
    }

    pub(crate) fn insert(&mut self, hash: AddressHash, now: T) -> bool {
        let age = now.millis_since(self.started);
        let full = self.current.len() >= self.profile.capacity;
        match self.profile.max_age {
            Some(max_age) if age >= max_age.saturating_mul(2) => {
                self.previous.clear();
                self.current.clear();
                self.started = now;
            }
            Some(max_age) if age >= max_age || full => self.turn_over(now),
            None if full => self.turn_over(now),
            _ => {}
        }
        if self.current.contains(&hash) || self.previous.contains(&hash) {
            return false;
        }
        self.current.add(hash);
        true
    }

    fn turn_over(&mut self, now: T) {
        self.previous = core::mem::take(&mut self.current);
        self.started = now;
    }
}
