mod rates;

use alloc::vec::Vec;

use std::collections::HashMap;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::hash::AddressHash;
use crate::iface_mode::{InterfaceMode, discovers_paths};
use crate::packet::{HeaderType, Packet, Propagation};
use crate::path::{PathRequest, path_request_via};

use super::iface_policy::PathRequestPolicy;
use super::interface::{InterfaceId, QueueAdmission};
use super::paths::{PATH_REQUEST_GATE, PATH_TABLE_CAPACITY, PathEntry};
use super::queue::TrafficClass;
use super::shared::Shared;
use rates::PrRates;

const ANSWER_GRACE: Duration = Duration::from_millis(400);
const ROAMING_GRACE: Duration = Duration::from_millis(1_500);
const SEARCH_TIMEOUT: Duration = Duration::from_secs(15);
const PER_HOP_TIMEOUT: Duration = Duration::from_secs(6);
const WAITING_CAPACITY: usize = 1_024;

#[derive(Debug)]
struct Waiting {
    requesters: Vec<InterfaceId>,
    expires: Instant,
    engaged: bool,
}

#[derive(Debug, Default)]
struct State {
    inflight: HashMap<AddressHash, Instant>,
    waiting: HashMap<AddressHash, Waiting>,
    rates: HashMap<InterfaceId, PrRates>,
}

#[derive(Debug, Default)]
pub(super) struct Discovery {
    state: Mutex<State>,
    pub(super) announces: Mutex<HashMap<AddressHash, Packet>>,
}

impl State {
    fn expire(&mut self, now: Instant) {
        self.inflight
            .retain(|_, at| now.saturating_duration_since(*at) < PATH_REQUEST_GATE);
        self.waiting.retain(|_, waiting| now < waiting.expires);
    }

    fn rates(&mut self, iface: InterfaceId, now: Instant) -> &mut PrRates {
        self.rates.entry(iface).or_insert_with(|| PrRates::new(now))
    }

    fn wait_on(&mut self, target: AddressHash, iface: InterfaceId, expires: Instant) -> bool {
        let full = self.waiting.len() >= WAITING_CAPACITY;
        let Some(waiting) = (match self.waiting.get_mut(&target) {
            Some(waiting) => Some(waiting),
            None if full => None,
            None => Some(self.waiting.entry(target).or_insert(Waiting {
                requesters: Vec::new(),
                expires,
                engaged: false,
            })),
        }) else {
            return false;
        };
        if !waiting.requesters.contains(&iface) {
            waiting.requesters.push(iface);
        }
        true
    }

    fn batch(
        &mut self,
        target: AddressHash,
        iface: InterfaceId,
        limited: bool,
        expires: Instant,
        now: Instant,
    ) -> bool {
        if self.inflight.contains_key(&target) {
            if !limited {
                self.wait_on(target, iface, expires);
            }
            return true;
        }
        if self.inflight.len() < WAITING_CAPACITY {
            self.inflight.insert(target, now);
        }
        false
    }
}

struct Seen {
    id: InterfaceId,
    mode: InterfaceMode,
    online: bool,
}

fn interfaces(shared: &Shared) -> Vec<Seen> {
    let interfaces = shared.interfaces.lock().unwrap();
    interfaces
        .iter()
        .map(|i| Seen {
            id: i.id,
            mode: i.mode,
            online: i.online.load(Ordering::Acquire),
        })
        .collect()
}

fn search_timeout(shared: &Shared, ifaces: &[Seen]) -> Duration {
    let slowest = ifaces
        .iter()
        .filter(|i| i.online)
        .map(|i| shared.first_hop_airtime(i.id))
        .max()
        .unwrap_or(0);
    let round_trip = match slowest {
        0 => Duration::ZERO,
        ms => Duration::from_millis(2 * ms) + PER_HOP_TIMEOUT,
    };
    SEARCH_TIMEOUT.max(round_trip)
}

fn path_response_copy(shared: &Shared, mut announce: Packet, hops: u8) -> Packet {
    announce.header_type = HeaderType::Type2;
    announce.propagation = Propagation::Transport;
    announce.transport = Some(shared.identity.public().hash());
    announce.hops = hops;
    announce.context = crate::path::CTX_PATH_RESPONSE;
    announce
}

pub(super) fn handle_path_request(
    shared: &Arc<Shared>,
    iface: InterfaceId,
    request: PathRequest,
    ingress_limited: bool,
) {
    let fresh = request
        .unique_tag()
        .is_some_and(|tag| shared.path_request_tags.lock().unwrap().insert(tag, 0));
    if !fresh {
        shared
            .routing_stats
            .filtered_packets
            .fetch_add(1, Ordering::Relaxed);
        return;
    }
    let now = Instant::now();
    let target = request.target;
    let transport = shared.routing.lock().unwrap().forward_announces;
    let policy = shared.iface_policy(iface);
    let ingress = policy
        .ingress
        .unwrap_or_else(|| shared.announce_admission.lock().unwrap().policy());
    let ifaces = interfaces(shared);
    let expires = now + search_timeout(shared, &ifaces);
    let (burst, batched) = {
        let mut state = shared.discovery.state.lock().unwrap();
        state.expire(now);
        if state.rates.len() > ifaces.len() {
            state
                .rates
                .retain(|id, _| ifaces.iter().any(|i| i.id == *id));
        }
        let rates = state.rates(iface, now);
        rates.received(now);
        let burst = rates.ingress_limited(now, &policy.path_requests, &ingress);
        let limited = ingress_limited || burst;
        (
            burst,
            transport && state.batch(target, iface, limited, expires, now),
        )
    };
    shared.with_iface(iface, |i| {
        i.stats.path_request_burst.store(burst, Ordering::Relaxed)
    });
    let limited = ingress_limited || burst;
    if batched {
        return;
    }
    let answered = if let Some(response) = shared.path_response(target) {
        shared.send_on_class(iface, response, TrafficClass::Control);
        true
    } else if transport && let Some(route) = shared.live_route(target) {
        let cached = shared
            .discovery
            .announces
            .lock()
            .unwrap()
            .get(&target)
            .cloned();
        if let Some(announce) = cached {
            answer_from_cache(shared, iface, &request, route, announce);
        }
        true
    } else {
        if transport {
            let search = Search {
                iface,
                request: &request,
                limited,
                expires,
                now,
            };
            search.run(shared, &ifaces, &policy.path_requests);
        }
        false
    };
    if answered {
        shared
            .discovery
            .state
            .lock()
            .unwrap()
            .inflight
            .remove(&target);
    }
}

fn answer_from_cache(
    shared: &Shared,
    iface: InterfaceId,
    request: &PathRequest,
    route: PathEntry,
    announce: Packet,
) {
    let roaming = shared.interface_mode(iface) == InterfaceMode::Roaming;
    if (roaming && route.iface == iface)
        || (request.requestor.is_some() && request.requestor == route.transport)
    {
        return;
    }
    let delay = ANSWER_GRACE
        + if roaming {
            ROAMING_GRACE
        } else {
            Duration::ZERO
        };
    let response = path_response_copy(shared, announce, route.hops.saturating_add(1));
    if shared.schedule_path_response(iface, response, delay) {
        shared
            .routing_stats
            .path_requests_answered
            .fetch_add(1, Ordering::Relaxed);
    }
}

struct Search<'a> {
    iface: InterfaceId,
    request: &'a PathRequest,
    limited: bool,
    expires: Instant,
    now: Instant,
}

impl Search<'_> {
    fn run(&self, shared: &Shared, ifaces: &[Seen], rates: &PathRequestPolicy) {
        let mode = shared.interface_mode(self.iface);
        let Some(modes) = (if rates.recursive {
            Some(&InterfaceMode::ALL[..])
        } else {
            discovers_paths(mode)
        }) else {
            return;
        };
        let target = self.request.target;
        {
            let mut state = shared.discovery.state.lock().unwrap();
            if state.waiting.get(&target).is_some_and(|w| w.engaged) {
                return;
            }
            if self.limited {
                shared
                    .routing_stats
                    .path_requests_ingress_limited
                    .fetch_add(1, Ordering::Relaxed);
                return;
            }
            if !state.wait_on(target, self.iface, self.expires) {
                return;
            }
            let waiting = state.waiting.get_mut(&target).expect("just added");
            waiting.engaged = true;
            waiting.expires = self.expires;
        }
        let ours = shared.identity.public().hash();
        let tag = self.request.tag().unwrap_or_default();
        let packet = match (self.request.stamp, <[u8; 16]>::try_from(tag)) {
            (Some(stamp), Ok(tag)) => crate::path::stamped_path_request(target, ours, &tag, &stamp),
            _ => path_request_via(target, Some(ours), tag),
        };
        for seen in ifaces {
            if seen.id != self.iface && seen.online && modes.contains(&seen.mode) {
                send_path_request(shared, seen.id, &packet, true, self.now);
            }
        }
        shared
            .routing_stats
            .path_requests_searched
            .fetch_add(1, Ordering::Relaxed);
    }
}

fn send_path_request(
    shared: &Shared,
    iface: InterfaceId,
    packet: &Packet,
    recursive: bool,
    now: Instant,
) -> bool {
    let rates = shared.iface_policy(iface).path_requests;
    if recursive {
        let limited = shared
            .discovery
            .state
            .lock()
            .unwrap()
            .rates(iface, now)
            .egress_limited(now, &rates);
        if limited {
            shared
                .routing_stats
                .path_requests_egress_limited
                .fetch_add(1, Ordering::Relaxed);
            return false;
        }
        if !shared.admit_recursive_path_request(iface, packet.encoded_len()) {
            return false;
        }
    }
    let queued = matches!(
        shared.push_to(iface, packet.clone(), TrafficClass::Control),
        QueueAdmission::Queued
    );
    if queued {
        shared
            .discovery
            .state
            .lock()
            .unwrap()
            .rates(iface, now)
            .sent(now);
    }
    queued
}

pub(super) fn broadcast_path_request(shared: &Arc<Shared>, target: AddressHash, tag: &[u8]) {
    if super::network_stamps::request_stamped_path(shared, target, tag) {
        return;
    }
    let transport = shared.routing.lock().unwrap().forward_announces;
    let requestor = transport.then(|| shared.identity.public().hash());
    let packet = path_request_via(target, requestor, tag);
    broadcast_path_packet(shared, &packet);
}

pub(super) fn broadcast_path_packet(shared: &Shared, packet: &Packet) {
    let now = Instant::now();
    for seen in interfaces(shared) {
        send_path_request(shared, seen.id, packet, false, now);
    }
}

impl Discovery {
    pub(super) fn awaits(&self, destination: AddressHash) -> bool {
        let now = Instant::now();
        self.state
            .lock()
            .unwrap()
            .waiting
            .get(&destination)
            .is_some_and(|waiting| now < waiting.expires)
    }

    pub(super) fn forget(&self, destination: AddressHash) {
        self.announces.lock().unwrap().remove(&destination);
    }
}

pub(super) fn announce_learned(shared: &Shared, announce: &Packet) {
    let destination = announce.destination;
    let over = {
        let mut cache = shared.discovery.announces.lock().unwrap();
        cache.insert(destination, announce.clone());
        cache.len() > PATH_TABLE_CAPACITY
    };
    if over {
        let routed = shared.path_table.lock().unwrap();
        let mut cache = shared.discovery.announces.lock().unwrap();
        cache.retain(|destination, _| routed.contains_key(destination));
    }
    let now = Instant::now();
    let waiting = {
        let mut state = shared.discovery.state.lock().unwrap();
        state.inflight.remove(&destination);
        state.waiting.remove(&destination)
    };
    let waiting = waiting.filter(|waiting| now < waiting.expires);
    for iface in waiting.map(|w| w.requesters).unwrap_or_default() {
        let hops = announce.hops.saturating_add(1);
        let response = path_response_copy(shared, announce.clone(), hops);
        shared.push_to(iface, response, TrafficClass::Control);
    }
}
