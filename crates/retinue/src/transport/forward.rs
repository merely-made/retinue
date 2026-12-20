use super::{
    BridgeRecord, BridgeUndo, InterfaceId, LinkBridge, Lookup, ReverseEntry, RouteEntry, RouteLife,
    Store, Tick, find_live, find_or_forget, record_bridge_undoably, refresh_bridge, take_reverse,
    undo_bridge,
};
use crate::hash::AddressHash;
use crate::iface_mode::{InterfaceMode, ModeFlags, announce_permitted};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Carriage {
    pub(crate) on: bool,
    pub(crate) ingress: bool,
    pub(crate) max_hops: u8,
}

impl Carriage {
    fn below_ceiling(&self, hops: u8) -> bool {
        hops.saturating_add(1) < self.max_hops
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Refusal {
    ThirdInterface,
    Unvalidated,
    Ingress,
    Egress,
    HopLimit,
    Duplicate,
    Unroutable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Transit<C> {
    Local,
    CarriageOff,
    Refused(Refusal),
    Carry(C),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Crossing {
    Traffic,
    Proof { verified: bool },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Cross {
    pub(crate) out: InterfaceId,
    pub(crate) destination: AddressHash,
    pub(crate) crossing: Crossing,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RouteTouch {
    ProveAlive(AddressHash),
    MarkUsed(AddressHash),
}

#[allow(clippy::too_many_arguments, reason = "the driver's inputs, each named")]
pub(crate) fn admit_crossing<T: Tick, S: Store<LinkBridge<T>>>(
    bridges: &S,
    link_id: &AddressHash,
    arrived: InterfaceId,
    proves: bool,
    now: T,
    ttl: u64,
    carriage: &Carriage,
    signed: impl FnOnce(AddressHash) -> Option<bool>,
) -> Transit<Cross> {
    let Some(bridge) = find_live(bridges, link_id, |bridge| !bridge.lapsed(now, ttl)) else {
        return Transit::Local;
    };
    if !carriage.on {
        return Transit::CarriageOff;
    }
    let out = if arrived == bridge.from {
        bridge.out
    } else if arrived == bridge.out {
        bridge.from
    } else {
        return Transit::Refused(Refusal::ThirdInterface);
    };
    let crossing = if proves {
        let checked = signed(bridge.destination);
        if arrived != bridge.out || checked == Some(false) {
            return Transit::Refused(Refusal::Unvalidated);
        }
        Crossing::Proof {
            verified: checked == Some(true),
        }
    } else if bridge.proof_deadline.is_some() {
        return Transit::Refused(Refusal::Unvalidated);
    } else {
        Crossing::Traffic
    };
    Transit::Carry(Cross {
        out,
        destination: bridge.destination,
        crossing,
    })
}

pub(crate) fn cross_gate(
    carriage: &Carriage,
    hops: u8,
    out: InterfaceId,
    is_new: impl FnOnce() -> bool,
    egress: impl FnOnce(InterfaceId) -> bool,
) -> Result<(), Refusal> {
    if !carriage.ingress {
        return Err(Refusal::Ingress);
    }
    if carriage.below_ceiling(hops) && !is_new() {
        return Err(Refusal::Duplicate);
    }
    if !egress(out) {
        return Err(Refusal::Egress);
    }
    if !carriage.below_ceiling(hops) {
        return Err(Refusal::HopLimit);
    }
    Ok(())
}

pub(crate) fn crossed<T: Tick, S: Store<LinkBridge<T>>>(
    bridges: &mut S,
    link_id: &AddressHash,
    now: T,
    cross: &Cross,
) -> RouteTouch {
    refresh_bridge(bridges, link_id, now, cross.crossing != Crossing::Traffic);
    match cross.crossing {
        Crossing::Proof { verified: true } => RouteTouch::ProveAlive(cross.destination),
        _ => RouteTouch::MarkUsed(cross.destination),
    }
}

pub(crate) fn forward_hop<T: Tick>(
    addressed: bool,
    hops: u8,
    carriage: &Carriage,
    is_new: impl FnOnce() -> bool,
    route: impl FnOnce() -> Option<RouteEntry<T>>,
    egress: impl FnOnce(InterfaceId) -> bool,
) -> Transit<RouteEntry<T>> {
    if !addressed {
        return Transit::Local;
    }
    if !carriage.on {
        return Transit::CarriageOff;
    }
    if !carriage.ingress {
        return Transit::Refused(Refusal::Ingress);
    }
    if !carriage.below_ceiling(hops) {
        return Transit::Refused(Refusal::HopLimit);
    }
    if !is_new() {
        return Transit::Refused(Refusal::Duplicate);
    }
    let Some(route) = route() else {
        return Transit::Refused(Refusal::Unroutable);
    };
    if !egress(route.iface) {
        return Transit::Refused(Refusal::Egress);
    }
    Transit::Carry(route)
}

#[cfg_attr(
    not(feature = "tokio"),
    allow(dead_code, reason = "the board sweeps instead (D18)")
)]
pub(crate) fn live_route<T: Tick, S: Store<RouteEntry<T>>>(
    routes: &mut S,
    destination: &AddressHash,
    now: T,
    life: impl RouteLife,
) -> Lookup<RouteEntry<T>> {
    find_or_forget(routes, destination, |route| route.live(now, &life))
}

#[allow(clippy::too_many_arguments, reason = "the driver's inputs, each named")]
pub(crate) fn admit_request<T: Tick, S: Store<LinkBridge<T>>>(
    bridges: &mut S,
    link_id: AddressHash,
    destination: AddressHash,
    from: InterfaceId,
    out: InterfaceId,
    now: T,
    deadline: T,
    capacity: usize,
    idle: u64,
) -> (BridgeRecord, BridgeUndo<T, S::Place>) {
    let bridge = LinkBridge {
        from,
        out,
        destination,
        seen: now,
        proof_deadline: Some(deadline),
    };
    record_bridge_undoably(bridges, link_id, bridge, capacity, idle)
}

pub(crate) fn unsent_request<T, S: Store<LinkBridge<T>>>(
    bridges: &mut S,
    link_id: &AddressHash,
    undo: BridgeUndo<T, S::Place>,
) {
    undo_bridge(bridges, link_id, undo);
}

#[allow(clippy::too_many_arguments, reason = "the driver's inputs, each named")]
pub(crate) fn reverse_proof<T: Tick, S: Store<ReverseEntry<T>>>(
    reverse: &mut S,
    key: &AddressHash,
    arrived: InterfaceId,
    link_proof: bool,
    hops: u8,
    now: T,
    timeout: u64,
    carriage: &Carriage,
    egress: impl FnOnce(InterfaceId) -> bool,
) -> Transit<InterfaceId> {
    if link_proof {
        return Transit::Local;
    }
    if !carriage.on {
        let usable = find_live(reverse, key, |entry| {
            !entry.expired(now, timeout) && entry.outbound == arrived
        });
        return if usable.is_some() {
            Transit::CarriageOff
        } else {
            Transit::Local
        };
    }
    let Some(back) = take_reverse(reverse, key, arrived, now, timeout) else {
        return Transit::Local;
    };
    if !carriage.ingress {
        return Transit::Refused(Refusal::Ingress);
    }
    if !egress(back) {
        return Transit::Refused(Refusal::Egress);
    }
    if !carriage.below_ceiling(hops) {
        return Transit::Refused(Refusal::HopLimit);
    }
    Transit::Carry(back)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RelayRefusal {
    PathResponse,
    Disabled,
    Duplicate,
    RateLimited,
    HopLimit,
}

pub(crate) fn relay_gate(
    path_response: bool,
    rate_blocked: impl FnOnce() -> bool,
    enabled: bool,
    is_new: impl FnOnce() -> bool,
    hops: u8,
    max_hops: u8,
) -> Result<(), RelayRefusal> {
    if path_response {
        return Err(RelayRefusal::PathResponse);
    }
    let blocked = rate_blocked();
    if !enabled {
        return Err(RelayRefusal::Disabled);
    }
    if !is_new() {
        return Err(RelayRefusal::Duplicate);
    }
    if blocked {
        return Err(RelayRefusal::RateLimited);
    }
    if hops.saturating_add(1) >= max_hops {
        return Err(RelayRefusal::HopLimit);
    }
    Ok(())
}

pub(crate) fn release_from<T: Tick, S: Store<RouteEntry<T>>>(
    routes: &S,
    destination: &AddressHash,
    now: T,
    life: impl RouteLife,
) -> Option<InterfaceId> {
    find_live(routes, destination, |route| route.live(now, &life)).map(|route| route.iface)
}

pub(crate) fn relay_targets<'a>(
    from: Option<InterfaceMode>,
    interfaces: impl IntoIterator<Item = (InterfaceId, InterfaceMode, ModeFlags)> + 'a,
    only: Option<&'a [InterfaceId]>,
) -> impl Iterator<Item = InterfaceId> + 'a {
    interfaces
        .into_iter()
        .filter(move |(id, mode, flags)| {
            only.is_none_or(|only| only.contains(id))
                && announce_permitted(*mode, from, false, *flags)
        })
        .map(|(id, _, _)| id)
}
