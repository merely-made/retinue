use super::{InterfaceId, LinkBridge, ReverseEntry, RouteEntry, RouteLife, Store, Tick};
use crate::hash::AddressHash;
use crate::iface_mode::InterfaceMode;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Removal {
    Expired,
    Evicted,
}

#[cfg_attr(
    not(feature = "tokio"),
    allow(dead_code, reason = "used by the endpoint")
)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Lookup<V> {
    Live(V),
    Expired(V),
    Missing,
}

pub(crate) fn find_live<'a, V, S: Store<V>>(
    store: &'a S,
    key: &AddressHash,
    live: impl FnOnce(&V) -> bool,
) -> Option<&'a V> {
    store.get(key).filter(|entry| live(entry))
}

#[cfg_attr(
    not(feature = "tokio"),
    allow(dead_code, reason = "used by the endpoint")
)]
pub(crate) fn find_or_forget<V: Copy, S: Store<V>>(
    store: &mut S,
    key: &AddressHash,
    live: impl FnOnce(&V) -> bool,
) -> Lookup<V> {
    match store.get(key).copied() {
        Some(entry) if live(&entry) => Lookup::Live(entry),
        Some(entry) => {
            store.remove(key);
            Lookup::Expired(entry)
        }
        None => Lookup::Missing,
    }
}

pub(crate) fn forget_interface<V, S: Store<V>>(
    store: &mut S,
    iface: InterfaceId,
    on: impl Fn(&V) -> [InterfaceId; 2],
) {
    store.retain(|_, entry| !on(entry).contains(&iface), |_, _, _| {});
}

pub(crate) fn record_route<T: Tick, S: Store<RouteEntry<T>>>(
    store: &mut S,
    key: AddressHash,
    mut route: RouteEntry<T>,
    capacity: usize,
    life: impl RouteLife,
    mut removed: impl FnMut(AddressHash, RouteEntry<T>, Removal),
) -> Option<RouteEntry<T>> {
    let now = route.learned;
    if let Some(old) = store.get(&key).filter(|old| old.live(now, &life)) {
        route.used = old.used;
    }
    if store.get(&key).is_none() {
        make_route_room(store, now, capacity, life, &mut removed);
    }
    store.insert(key, route).ok().flatten()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Standing<T> {
    NeverUsed { left: u64, learned: T },
    Used(T),
}

pub(crate) fn make_route_room<T: Tick, S: Store<RouteEntry<T>>>(
    store: &mut S,
    now: T,
    capacity: usize,
    life: impl RouteLife,
    mut removed: impl FnMut(AddressHash, RouteEntry<T>, Removal),
) {
    if store.len() < capacity {
        return;
    }
    store.retain(
        |_, entry| entry.live(now, &life),
        |gone, entry, _| removed(gone, entry, Removal::Expired),
    );
    let standing = |entry: &RouteEntry<T>| {
        Some(entry.used.map_or_else(
            || {
                Standing::NeverUsed {
                    left: life
                        .lifetime(entry.mode)
                        .saturating_sub(now.millis_since(entry.learned)),
                    learned: entry.learned,
                }
            },
            Standing::Used,
        ))
    };
    if store.len() >= capacity
        && let Some(lowest) = store.least(standing)
        && let Some((entry, _)) = store.remove(&lowest)
    {
        removed(lowest, entry, Removal::Evicted);
    }
}

pub(crate) fn mark_route_used<T: Tick, S: Store<RouteEntry<T>>>(
    store: &mut S,
    key: &AddressHash,
    now: T,
    life: impl RouteLife,
) -> bool {
    match store.get_mut(key) {
        Some(entry) if entry.live(now, &life) => {
            entry.used = Some(now);
            true
        }
        _ => false,
    }
}

pub(crate) fn prove_route_alive<T: Tick, S: Store<RouteEntry<T>>>(
    store: &mut S,
    key: &AddressHash,
    now: T,
    mode: impl FnOnce(InterfaceId) -> InterfaceMode,
    life: impl RouteLife,
) -> bool {
    match store.get_mut(key) {
        Some(entry) if entry.live(now, &life) => {
            entry.learned = now;
            entry.used = Some(now);
            entry.mode = mode(entry.iface);
            true
        }
        _ => false,
    }
}

pub(crate) fn sweep_routes<T: Tick, S: Store<RouteEntry<T>>>(
    store: &mut S,
    now: T,
    life: impl RouteLife,
    expired: impl FnMut(AddressHash, RouteEntry<T>),
) {
    store.sweep(|entry| !entry.live(now, &life), expired);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BridgeRecord {
    Known,
    New { evicted: Option<AddressHash> },
    Refused,
}

#[cfg(test)]
pub(crate) fn record_bridge<T: Tick, S: Store<LinkBridge<T>>>(
    store: &mut S,
    link_id: AddressHash,
    bridge: LinkBridge<T>,
    capacity: usize,
    idle: u64,
) -> BridgeRecord {
    record_bridge_undoably(store, link_id, bridge, capacity, idle).0
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BridgeUndo<T, P> {
    Nothing,
    Replaced(LinkBridge<T>),
    Added {
        evicted: Option<(AddressHash, LinkBridge<T>, P)>,
    },
}

pub(crate) fn record_bridge_undoably<T: Tick, S: Store<LinkBridge<T>>>(
    store: &mut S,
    link_id: AddressHash,
    bridge: LinkBridge<T>,
    capacity: usize,
    idle: u64,
) -> (BridgeRecord, BridgeUndo<T, S::Place>) {
    if let Some(existing) = store.get_mut(&link_id) {
        let mut undo = BridgeUndo::Nothing;
        if existing.proof_deadline.is_some() {
            undo = BridgeUndo::Replaced(*existing);
            *existing = bridge;
        }
        return (BridgeRecord::Known, undo);
    }
    let now = bridge.seen;
    let mut evicted = None;
    if store.len() >= capacity {
        let Some(stalest) = store
            .least(|entry| entry.proof_deadline.is_some().then_some(entry.seen))
            .or_else(|| store.least(|entry| entry.idle(now, idle).then_some(entry.seen)))
        else {
            return (BridgeRecord::Refused, BridgeUndo::Nothing);
        };
        evicted = store
            .remove(&stalest)
            .map(|(entry, place)| (stalest, entry, place));
    }
    match store.insert(link_id, bridge) {
        Ok(_) => (
            BridgeRecord::New {
                evicted: evicted.map(|(key, _, _)| key),
            },
            BridgeUndo::Added { evicted },
        ),
        Err(_) => (BridgeRecord::Refused, BridgeUndo::Nothing),
    }
}

pub(crate) fn undo_bridge<T, S: Store<LinkBridge<T>>>(
    store: &mut S,
    link_id: &AddressHash,
    undo: BridgeUndo<T, S::Place>,
) {
    match undo {
        BridgeUndo::Nothing => {}
        BridgeUndo::Replaced(old) => {
            if let Some(entry) = store.get_mut(link_id) {
                *entry = old;
            }
        }
        BridgeUndo::Added { evicted } => {
            store.remove(link_id);
            if let Some((key, entry, place)) = evicted {
                store.restore(key, entry, place);
            }
        }
    }
}

pub(crate) fn refresh_bridge<T: Tick, S: Store<LinkBridge<T>>>(
    store: &mut S,
    link_id: &AddressHash,
    now: T,
    proves: bool,
) -> bool {
    let Some(bridge) = store.get_mut(link_id) else {
        return false;
    };
    if proves {
        bridge.proof_deadline = None;
    }
    bridge.seen = now;
    true
}

pub(crate) fn sweep_bridges<T: Tick, S: Store<LinkBridge<T>>>(
    store: &mut S,
    now: T,
    ttl: u64,
    lapsed: impl FnMut(AddressHash, LinkBridge<T>),
) {
    store.sweep(|bridge| bridge.lapsed(now, ttl), lapsed);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Displaced<T, P> {
    pub(crate) key: AddressHash,
    pub(crate) entry: ReverseEntry<T>,
    pub(crate) place: P,
}

pub(crate) fn record_reverse<T: Tick, S: Store<ReverseEntry<T>>>(
    store: &mut S,
    key: AddressHash,
    entry: ReverseEntry<T>,
    capacity: usize,
    timeout: u64,
    mut displaced: impl FnMut(Displaced<T, S::Place>),
) {
    let now = entry.at;
    if let Some((old, place)) = store.remove(&key) {
        displaced(Displaced {
            key,
            entry: old,
            place,
        });
    } else if store.len() >= capacity {
        store.retain(
            |_, old| !old.expired(now, timeout),
            |key, entry, place| displaced(Displaced { key, entry, place }),
        );
        if store.len() >= capacity
            && let Some(oldest) = store.least(|old| Some(old.at))
            && let Some((entry, place)) = store.remove(&oldest)
        {
            displaced(Displaced {
                key: oldest,
                entry,
                place,
            });
        }
    }
    let _ = store.insert(key, entry);
}

pub(crate) fn restore_reverse<T, S: Store<ReverseEntry<T>>>(
    store: &mut S,
    key: &AddressHash,
    displaced: impl IntoIterator<Item = Displaced<T, S::Place>>,
) {
    store.remove(key);
    for old in displaced {
        store.restore(old.key, old.entry, old.place);
    }
}

pub(crate) fn take_reverse<T: Tick, S: Store<ReverseEntry<T>>>(
    store: &mut S,
    key: &AddressHash,
    arrived: InterfaceId,
    now: T,
    timeout: u64,
) -> Option<InterfaceId> {
    let (entry, _) = store.remove(key)?;
    (!entry.expired(now, timeout) && entry.outbound == arrived).then_some(entry.received)
}

pub(crate) fn sweep_reverse<T: Tick, S: Store<ReverseEntry<T>>>(
    store: &mut S,
    now: T,
    timeout: u64,
) {
    store.retain(|_, entry| !entry.expired(now, timeout), |_, _, _| {});
}
