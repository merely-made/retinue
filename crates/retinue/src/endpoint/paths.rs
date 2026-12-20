use alloc::vec::Vec;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use crate::announce::AnnounceBlob;
use crate::announce_freshness::{AnnounceFreshness, AnnounceFreshnessCandidate};
use crate::hash::AddressHash;
use crate::node::InterfaceMode;
use crate::packet::Packet;
use crate::transport::{self, Lookup, Removal, RouteEntry, RouteLife, find_live};

use super::announces::duration_ticks;
use super::dedup::SEEN_ANNOUNCES;
use super::entropy::fill_random;
use super::interface::InterfaceId;
use super::registration::host_announce_seconds;
use super::runtime::Endpoint;
use super::shared::Shared;

#[cfg(not(test))]
pub(super) const PATH_TABLE_CAPACITY: usize = DESKTOP_PATH_TABLE_CAPACITY;
#[cfg(test)]
pub(super) const PATH_TABLE_CAPACITY: usize = 4;

pub(crate) const DESKTOP_PATH_TABLE_CAPACITY: usize = 4096;

#[cfg(not(test))]
pub(super) const PATH_REQUEST_MIN_INTERVAL: Duration = Duration::from_secs(20);
#[cfg(test)]
pub(super) const PATH_REQUEST_MIN_INTERVAL: Duration = Duration::from_millis(60);

pub(super) const PATH_REQUEST_GLOBAL_MAX: usize = 8;

pub(super) const PATH_REQUEST_GATE: Duration = Duration::from_secs(45);

pub(super) type PathEntry = RouteEntry<Instant>;

const UNUSED_PATH_LINGER: Duration = Duration::from_secs(105 * 60);
const UNUSED_PATH_LINGER_LEAF: Duration = Duration::from_secs(12 * 60);
const PATH_SLOW_BITRATE: u64 = 25_000;
const PATH_SLOW_LINGER_FACTOR: u64 = 10;

#[derive(Clone, Copy)]
pub(super) struct PathLife<'a> {
    shared: &'a Shared,
    full: u64,
    linger: u64,
}

impl RouteLife for PathLife<'_> {
    fn lifetime(&self, mode: InterfaceMode) -> u64 {
        mode.route_ttl(self.full)
    }

    fn linger(&self, iface: InterfaceId) -> Option<u64> {
        let slow = self.shared.first_hop_airtime(iface)
            > crate::node::first_hop_airtime(PATH_SLOW_BITRATE);
        Some(if slow {
            self.linger.saturating_mul(PATH_SLOW_LINGER_FACTOR)
        } else {
            self.linger
        })
    }
}

pub(super) fn make_room_for_path(
    paths: &mut HashMap<AddressHash, PathEntry>,
    now: Instant,
    life: PathLife<'_>,
) -> bool {
    let mut evicted = false;
    transport::make_route_room(paths, now, PATH_TABLE_CAPACITY, life, |_, _, removal| {
        evicted |= removal == Removal::Evicted;
    });
    evicted
}

impl PathEntry {
    pub(super) fn live_at(&self, now: Instant, life: PathLife<'_>) -> bool {
        self.live(now, &life)
    }
}

impl Shared {
    pub(super) fn mark_path_used(&self, dest: AddressHash) {
        let now = Instant::now();
        let life = self.path_life();
        self.write_diagnostic(|| {
            let mut paths = self.path_table.lock().unwrap();
            let marked = transport::mark_route_used(&mut *paths, &dest, now, life);
            ((), marked)
        });
    }

    pub(super) fn prove_path_alive(&self, dest: AddressHash) {
        let now = Instant::now();
        let life = self.path_life();
        self.write_diagnostic(|| {
            let mut paths = self.path_table.lock().unwrap();
            let proved = transport::prove_route_alive(
                &mut *paths,
                &dest,
                now,
                |iface| self.interface_mode(iface),
                life,
            );
            ((), proved)
        });
    }

    pub(super) fn path_life(&self) -> PathLife<'_> {
        let transport = self.routing.lock().unwrap().forward_packets && !self.local.attached();
        let linger = if transport {
            UNUSED_PATH_LINGER
        } else {
            UNUSED_PATH_LINGER_LEAF
        };
        PathLife {
            shared: self,
            full: duration_ticks(self.route_ttl()),
            linger: duration_ticks(linger),
        }
    }

    pub(super) fn route_ttl(&self) -> Duration {
        Duration::from_millis(self.route_ttl_ms.load(Ordering::Relaxed))
    }

    pub(super) fn path_response(&self, target: AddressHash) -> Option<Packet> {
        self.path_response_at(target, host_announce_seconds())
    }

    pub(super) fn path_response_at(
        &self,
        target: AddressHash,
        source_seconds: u64,
    ) -> Option<Packet> {
        if self.stamp_policy().stamp_destinations && self.own_network_stamp(target).is_none() {
            return None;
        }
        let (name, app_data, source) = {
            let reg = self.registered.lock().unwrap();
            let r = reg.iter().find(|r| r.dest == target)?;
            (
                r.name.clone(),
                r.app_data.clone(),
                r.app_data_source.clone(),
            )
        };
        let app_data = source.map_or(app_data, |source| source(source_seconds));
        let ratchet = self.advertised_ratchet(target, source_seconds);
        let mut pkt = self.build_announce_at(&name, ratchet.as_ref(), &app_data, source_seconds);
        pkt.context = crate::path::CTX_PATH_RESPONSE;
        Some(pkt)
    }

    pub(super) fn has_live_route(&self, dest: AddressHash) -> bool {
        self.live_route(dest).is_some()
    }

    pub(super) fn live_route(&self, dest: AddressHash) -> Option<PathEntry> {
        let life = self.path_life();
        let paths = self.path_table.lock().unwrap();
        find_live(&*paths, &dest, |entry| entry.live_at(Instant::now(), life)).copied()
    }

    pub(super) fn gravity_repoints(
        &self,
        table: &AnnounceFreshness,
        candidate: AnnounceFreshnessCandidate,
        iface: InterfaceId,
        hops: u8,
    ) -> bool {
        let Some(route) = self.live_route(candidate.destination) else {
            return false;
        };
        if hops > route.hops
            || self.iface_policy(iface).gravity <= self.iface_policy(route.iface).gravity
        {
            return false;
        }
        AnnounceBlob::mint(candidate.blob.nonce(), candidate.timebase() + 1).is_ok_and(|blob| {
            let next = AnnounceFreshnessCandidate { blob, ..candidate };
            table.evaluate(next, true).is_accepted()
        })
    }

    pub(super) fn forget_path(&self, dest: AddressHash) {
        self.write_diagnostic(|| ((), self.path_table.lock().unwrap().remove(&dest).is_some()));
        self.discovery.forget(dest);
    }

    pub(super) fn learn_path(
        &self,
        dest: AddressHash,
        iface: InterfaceId,
        hops: u8,
        transport: Option<AddressHash>,
    ) {
        self.learn_path_at(dest, iface, hops, transport, Instant::now());
    }

    pub(super) fn learn_path_at(
        &self,
        dest: AddressHash,
        iface: InterfaceId,
        hops: u8,
        transport: Option<AddressHash>,
        now: Instant,
    ) {
        let mode = self.interface_mode(iface);
        let mut evicted = Vec::new();
        let learned = self.write_diagnostic(|| {
            let mut t = self.path_table.lock().unwrap();
            let life = self.path_life();
            let next = PathEntry {
                iface,
                transport,
                hops,
                learned: now,
                mode,
                used: None,
            };
            let replaced = transport::record_route(
                &mut *t,
                dest,
                next,
                PATH_TABLE_CAPACITY,
                life,
                |gone, _, removal| {
                    evicted.push(gone);
                    if removal == Removal::Evicted {
                        self.routing_stats
                            .paths_evicted
                            .fetch_add(1, Ordering::Relaxed);
                    }
                },
            );
            (next, replaced != Some(next))
        });
        evicted
            .into_iter()
            .for_each(|gone| self.discovery.forget(gone));
        self.tunnel_path_learned(dest, &learned);
    }

    pub(super) fn destinations_in_use(&self) -> HashSet<AddressHash> {
        let life = self.path_life();
        let now = Instant::now();
        let mut in_use: HashSet<AddressHash> = self
            .path_table
            .lock()
            .unwrap()
            .iter()
            .filter(|(_, entry)| entry.live_at(now, life))
            .map(|(destination, _)| *destination)
            .collect();
        in_use.extend(
            self.links
                .lock()
                .unwrap()
                .values()
                .filter_map(|entry| entry.remote.destination),
        );
        in_use
    }

    pub(super) fn path_iface(&self, dest: AddressHash) -> Option<InterfaceId> {
        self.path_entry(dest).map(|entry| entry.iface)
    }

    pub(super) fn path_entry(&self, dest: AddressHash) -> Option<PathEntry> {
        let life = self.path_life();
        let (entry, expired) = self.write_diagnostic(|| {
            let mut t = self.path_table.lock().unwrap();
            match transport::live_route(&mut *t, &dest, Instant::now(), life) {
                Lookup::Live(e) => ((Some(e), false), false),
                Lookup::Expired(_) => ((None, true), true),
                Lookup::Missing => ((None, false), false),
            }
        });
        if expired {
            self.discovery.forget(dest);
        }
        entry
    }

    fn path_request_within_budget(&self, dest: AddressHash) -> bool {
        let mut budget = self.path_request_budget.lock().unwrap();
        let mut stamps = self.path_request_stamps.lock().unwrap();
        let now = Instant::now();
        if let Some(&last) = budget.get(&dest)
            && now.duration_since(last) < PATH_REQUEST_MIN_INTERVAL
        {
            return false;
        }
        while let Some(&oldest) = stamps.front()
            && now.duration_since(oldest) >= PATH_REQUEST_MIN_INTERVAL
        {
            stamps.pop_front();
        }
        if stamps.len() >= PATH_REQUEST_GLOBAL_MAX {
            return false;
        }
        if budget.len() > SEEN_ANNOUNCES {
            let keep = PATH_REQUEST_MIN_INTERVAL.max(PATH_REQUEST_GATE);
            budget.retain(|_, t| now.duration_since(*t) < keep);
        }
        budget.insert(dest, now);
        stamps.push_back(now);
        true
    }

    pub(super) fn path_requested_within(&self, dest: AddressHash, window: Duration) -> bool {
        let budget = self.path_request_budget.lock().unwrap();
        budget.get(&dest).is_some_and(|at| at.elapsed() < window)
    }
}

impl Endpoint {
    pub fn request_path(&self, dest: AddressHash) -> bool {
        if !self.shared.path_request_within_budget(dest) {
            return false;
        }
        let mut tag = [0u8; crate::path::TAG_LEN];
        fill_random(&mut tag);
        super::discovery::broadcast_path_request(&self.shared, dest, &tag);
        true
    }

    pub fn has_path(&self, dest: AddressHash) -> bool {
        self.shared.path_iface(dest).is_some()
    }
}
