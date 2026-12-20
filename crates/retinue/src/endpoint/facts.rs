use alloc::vec::Vec;

use std::collections::HashSet;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use crate::hash::AddressHash;
use crate::identity::Identity;
use crate::transport::{Lookup, find_or_forget};

use super::interface::InterfaceId;
use super::runtime::Endpoint;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AnnounceFact {
    pub destination: AddressHash,
    pub identity: Identity,
    pub app_data: Vec<u8>,
    pub interface: InterfaceId,
    pub hops: u8,
    pub transport: Option<AddressHash>,
    pub sequence: u64,
}

pub type PeerAnnounce = AnnounceFact;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RouteFact {
    pub destination: AddressHash,
    pub interface: InterfaceId,
    pub transport: Option<AddressHash>,
    pub hops: u8,
    pub age: Duration,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LinkDirection {
    Inbound,
    Outbound,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LinkFactKind {
    BestEffort,
    Reliable,
    Resource,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LinkRemoteFact {
    pub destination: Option<AddressHash>,
    pub identity: Option<Identity>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LinkFact {
    pub id: AddressHash,
    pub interface: InterfaceId,
    pub kind: LinkFactKind,
    pub direction: LinkDirection,
    pub remote: LinkRemoteFact,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EndpointFacts {
    pub generation: u64,
    pub interfaces: Vec<InterfaceId>,
    pub routes: Vec<RouteFact>,
    pub links: Vec<LinkFact>,
    pub expired_routes: u64,
}

impl Endpoint {
    pub fn route_to(&self, dest: AddressHash) -> Option<(InterfaceId, u8)> {
        self.route_to_at(dest, Instant::now())
    }

    pub(super) fn route_to_at(&self, dest: AddressHash, now: Instant) -> Option<(InterfaceId, u8)> {
        let life = self.shared.path_life();
        self.shared.write_diagnostic(|| {
            let mut t = self.shared.path_table.lock().unwrap();
            match find_or_forget(&mut *t, &dest, |e| e.live_at(now, life)) {
                Lookup::Live(e) => (Some((e.iface, e.hops)), false),
                Lookup::Expired(_) => (None, true),
                Lookup::Missing => (None, false),
            }
        })
    }

    pub fn route_facts_at(&self, captured_at: Instant) -> Vec<RouteFact> {
        let interfaces = self.interface_ids();
        self.route_facts_for_interfaces_at(captured_at, &interfaces)
            .0
    }

    fn route_facts_for_interfaces_at(
        &self,
        captured_at: Instant,
        interfaces: &[InterfaceId],
    ) -> (Vec<RouteFact>, u64) {
        let interfaces: HashSet<_> = interfaces.iter().copied().collect();
        let life = self.shared.path_life();
        let table = self.shared.path_table.lock().unwrap();
        let mut expired_routes = 0_u64;
        let mut facts = Vec::new();
        for (destination, entry) in table.iter() {
            if !interfaces.contains(&entry.iface) {
                continue;
            }
            let age = captured_at
                .checked_duration_since(entry.learned)
                .unwrap_or_default();
            if !entry.live_at(captured_at, life) {
                expired_routes = expired_routes.saturating_add(1);
                continue;
            }
            facts.push(RouteFact {
                destination: *destination,
                interface: entry.iface,
                transport: entry.transport,
                hops: entry.hops,
                age,
            });
        }
        facts.sort_unstable_by_key(|fact| fact.destination);
        (facts, expired_routes)
    }

    pub fn link_facts(&self) -> Vec<LinkFact> {
        let interfaces = self.interface_ids();
        self.link_facts_for_interfaces(&interfaces)
    }

    fn link_facts_for_interfaces(&self, interfaces: &[InterfaceId]) -> Vec<LinkFact> {
        let interfaces: HashSet<_> = interfaces.iter().copied().collect();
        let links = self.shared.links.lock().unwrap();
        let mut facts: Vec<_> = links
            .iter()
            .filter_map(|(id, entry)| {
                interfaces.contains(&entry.iface).then_some(LinkFact {
                    id: *id,
                    interface: entry.iface,
                    kind: entry.kind.fact_kind(),
                    direction: entry.direction,
                    remote: entry.remote,
                })
            })
            .collect();
        facts.sort_unstable_by_key(|fact| fact.id);
        facts
    }

    pub fn diagnostic_facts_at(&self, captured_at: Instant) -> EndpointFacts {
        let (generation, (interfaces, routes, links, expired_routes)) =
            self.shared.capture_diagnostic(|| {
                let interfaces = self.interface_ids();
                let (routes, expired_routes) =
                    self.route_facts_for_interfaces_at(captured_at, &interfaces);
                let links = self.link_facts_for_interfaces(&interfaces);
                (interfaces, routes, links, expired_routes)
            });
        EndpointFacts {
            generation,
            routes,
            links,
            interfaces,
            expired_routes,
        }
    }

    pub fn diagnostic_generation(&self) -> u64 {
        self.shared.diagnostic_generation.load(Ordering::Acquire)
    }
}
