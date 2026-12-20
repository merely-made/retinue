#[cfg(doc)]
use super::first_hop_airtime;
use super::tables::RouteSlot;
use super::{
    AirtimeTableFull, InterfaceId, InterfaceMode, InterfaceModeTableFull, NextHop, Node,
    REVERSE_TIMEOUT,
};
use crate::hash::AddressHash;
use crate::transport::{
    self, Removal, RouteEntry, find_live, record_route, sweep_bridges, sweep_reverse, sweep_routes,
};

impl<const PEERS: usize, const ACTIONS: usize, const LINKS: usize, const ROUTES: usize>
    Node<PEERS, ACTIONS, LINKS, ROUTES>
{
    pub fn route_count(&self) -> usize {
        self.routes.len()
    }

    pub fn route_to(&mut self, destination: AddressHash, now: u64) -> Option<(InterfaceId, u8)> {
        self.expire_routes(now);
        self.live_route(destination, now)
            .map(|route| (route.iface, route.hops))
    }

    pub fn next_hop(&self, destination: AddressHash, now: u64) -> Option<NextHop> {
        self.live_route(destination, now).map(|route| NextHop {
            interface: route.iface,
            via: route.transport,
            hops: route.hops,
        })
    }

    pub fn first_hop_airtime(&self, interface: InterfaceId) -> u64 {
        self.first_hop_airtime
            .iter()
            .find(|(id, _)| *id == interface)
            .map_or(0, |(_, allowance)| *allowance)
    }

    pub fn set_first_hop_airtime(
        &mut self,
        interface: InterfaceId,
        allowance: u64,
    ) -> Result<(), AirtimeTableFull> {
        self.name_interface(interface);
        let existing = self
            .first_hop_airtime
            .iter()
            .position(|(id, _)| *id == interface);
        match (existing, allowance) {
            (Some(index), 0) => {
                self.first_hop_airtime.swap_remove(index);
            }
            (Some(index), _) => self.first_hop_airtime[index].1 = allowance,
            (None, 0) => {}
            (None, _) => self
                .first_hop_airtime
                .push((interface, allowance))
                .map_err(|_| AirtimeTableFull)?,
        }
        Ok(())
    }

    pub fn interface_mode(&self, interface: InterfaceId) -> InterfaceMode {
        mode_on(&self.interface_modes, interface)
    }

    pub fn set_interface_mode(
        &mut self,
        interface: InterfaceId,
        mode: InterfaceMode,
    ) -> Result<(), InterfaceModeTableFull> {
        self.name_interface(interface);
        let existing = self
            .interface_modes
            .iter()
            .position(|(id, _)| *id == interface);
        match (existing, mode) {
            (Some(index), InterfaceMode::Full) => {
                self.interface_modes.swap_remove(index);
            }
            (Some(index), _) => self.interface_modes[index].1 = mode,
            (None, InterfaceMode::Full) => {}
            (None, _) => self
                .interface_modes
                .push((interface, mode))
                .map_err(|_| InterfaceModeTableFull)?,
        }
        Ok(())
    }

    pub fn forget_interface(&mut self, interface: InterfaceId) {
        transport::forget_interface(&mut self.routes, interface, |route| {
            [route.iface, route.iface]
        });
        transport::forget_interface(&mut self.bridges, interface, |bridge| {
            [bridge.from, bridge.out]
        });
        transport::forget_interface(&mut self.reverse, interface, |entry| {
            [entry.received, entry.outbound]
        });
        self.rebroadcasts.forget_interface(interface);
        self.announce_caps.retain(|(id, _)| *id != interface);
        for (_, cap) in &mut self.announce_caps {
            cap.forget_interface(interface);
        }
        self.first_hop_airtime.retain(|(id, _)| *id != interface);
        self.interface_modes.retain(|(id, _)| *id != interface);
        self.interfaces.retain(|id| *id != interface);
    }

    pub(super) fn name_interface(&mut self, interface: InterfaceId) {
        if !self.interfaces.contains(&interface) {
            let _ = self.interfaces.push(interface);
        }
    }

    pub(super) fn expire_transport_state(&mut self, now: u64) {
        self.expire_routes(now);
        let counters = &mut self.transport_counters;
        sweep_bridges(&mut self.bridges, now, self.transport.bridge_ttl, |_, _| {
            counters.expired_bridges = counters.expired_bridges.saturating_add(1);
        });
        sweep_reverse(&mut self.reverse, now, REVERSE_TIMEOUT);
    }

    fn expire_routes(&mut self, now: u64) {
        let route_ttl = self.transport.route_ttl;
        let counters = &mut self.transport_counters;
        sweep_routes(&mut self.routes, now, lifetimes(route_ttl), |_, _| {
            counters.expired_routes = counters.expired_routes.saturating_add(1);
        });
    }

    fn live_route(&self, destination: AddressHash, now: u64) -> Option<&RouteEntry<u64>> {
        let route_ttl = self.transport.route_ttl;
        find_live(&self.routes, &destination, |route| {
            route.live(now, &lifetimes(route_ttl))
        })
    }

    pub(super) fn live_route_slot(&self, destination: AddressHash, now: u64) -> Option<&RouteSlot> {
        let route_ttl = self.transport.route_ttl;
        self.routes
            .iter()
            .find(|route| route.key == destination && route.entry.live(now, &lifetimes(route_ttl)))
    }

    pub(super) fn learn_route(
        &mut self,
        destination: AddressHash,
        interface: InterfaceId,
        hops: u8,
        transport: Option<AddressHash>,
        now: u64,
    ) {
        if destination == self.destination() {
            return;
        }
        self.expire_routes(now);
        let mode = self.interface_mode(interface);
        let route = RouteEntry {
            iface: interface,
            transport,
            hops,
            learned: now,
            mode,
            used: None,
        };
        let route_ttl = self.transport.route_ttl;
        let counters = &mut self.transport_counters;
        record_route(
            &mut self.routes,
            destination,
            route,
            ROUTES,
            lifetimes(route_ttl),
            |_, _, removal| {
                if removal == Removal::Evicted {
                    counters.evicted_routes = counters.evicted_routes.saturating_add(1);
                }
            },
        );
    }

    pub(super) fn mark_route_used(&mut self, destination: AddressHash, now: u64) {
        let route_ttl = self.transport.route_ttl;
        transport::mark_route_used(&mut self.routes, &destination, now, lifetimes(route_ttl));
    }

    pub(super) fn prove_route_alive(&mut self, destination: AddressHash, now: u64) {
        let route_ttl = self.transport.route_ttl;
        let modes = &self.interface_modes;
        transport::prove_route_alive(
            &mut self.routes,
            &destination,
            now,
            |interface| mode_on(modes, interface),
            lifetimes(route_ttl),
        );
    }
}

pub(super) fn lifetimes(full: u64) -> impl Fn(InterfaceMode) -> u64 + Copy {
    move |mode: InterfaceMode| mode.route_ttl(full)
}

fn mode_on(modes: &[(InterfaceId, InterfaceMode)], interface: InterfaceId) -> InterfaceMode {
    modes
        .iter()
        .find(|(id, _)| *id == interface)
        .map_or(InterfaceMode::Full, |(_, mode)| *mode)
}
