use super::{InterfaceId, Tick};
use crate::hash::AddressHash;
use crate::iface_mode::InterfaceMode;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct RouteEntry<T> {
    pub(crate) iface: InterfaceId,
    pub(crate) transport: Option<AddressHash>,
    pub(crate) hops: u8,
    pub(crate) learned: T,
    pub(crate) mode: InterfaceMode,
    pub(crate) used: Option<T>,
}

pub(crate) trait RouteLife {
    fn lifetime(&self, mode: InterfaceMode) -> u64;
    fn linger(&self, iface: InterfaceId) -> Option<u64>;
}

impl<F: Fn(InterfaceMode) -> u64> RouteLife for F {
    fn lifetime(&self, mode: InterfaceMode) -> u64 {
        self(mode)
    }
    fn linger(&self, _: InterfaceId) -> Option<u64> {
        None
    }
}

impl<T: Tick> RouteEntry<T> {
    pub(crate) fn live(&self, now: T, life: &impl RouteLife) -> bool {
        let age = now.millis_since(self.learned);
        age < life.lifetime(self.mode)
            && (self.used.is_some() || life.linger(self.iface).is_none_or(|linger| age < linger))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct LinkBridge<T> {
    pub(crate) from: InterfaceId,
    pub(crate) out: InterfaceId,
    pub(crate) destination: AddressHash,
    pub(crate) seen: T,
    pub(crate) proof_deadline: Option<T>,
}

impl<T: Tick> LinkBridge<T> {
    pub(crate) fn lapsed(&self, now: T, ttl: u64) -> bool {
        self.proof_deadline
            .map_or(now.millis_since(self.seen) >= ttl, |deadline| {
                now >= deadline
            })
    }

    pub(crate) fn idle(&self, now: T, idle: u64) -> bool {
        now.millis_since(self.seen) >= idle
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ReverseEntry<T> {
    pub(crate) received: InterfaceId,
    pub(crate) outbound: InterfaceId,
    pub(crate) at: T,
}

impl<T: Tick> ReverseEntry<T> {
    pub(crate) fn expired(&self, now: T, timeout: u64) -> bool {
        now.millis_since(self.at) >= timeout
    }
}
