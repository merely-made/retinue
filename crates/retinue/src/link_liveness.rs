use crate::link::{KEEPALIVE_REQUEST, KEEPALIVE_RESPONSE, Link};
use crate::packet::Packet;

pub const KEEPALIVE_MIN: u64 = 5_000;
pub const KEEPALIVE_MAX: u64 = 360_000;
const KEEPALIVE_MAX_RTT: u64 = 1_750;
const STALE_FACTOR: u64 = 2;
const KEEPALIVE_TIMEOUT_FACTOR: u64 = 4;
pub const STALE_GRACE: u64 = 5_000;

pub const fn keepalive_interval(rtt: u64) -> u64 {
    let interval = rtt.saturating_mul(KEEPALIVE_MAX) / KEEPALIVE_MAX_RTT;
    if interval < KEEPALIVE_MIN {
        KEEPALIVE_MIN
    } else if interval > KEEPALIVE_MAX {
        KEEPALIVE_MAX
    } else {
        interval
    }
}

pub const fn handshake_timeout(hops: u8) -> u64 {
    crate::node::LINK_ESTABLISHMENT_TIMEOUT_PER_HOP * (hops as u64 + 1) + KEEPALIVE_MAX
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Due {
    Keepalive,
    Teardown,
    HandshakeTimeout,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    Handshake {
        since: u64,
        deadline: u64,
    },
    Active,
    Stale {
        close_at: u64,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Liveness {
    initiator: bool,
    state: State,
    rtt: Option<u64>,
    keepalive: u64,
    last_inbound: u64,
    last_outbound: u64,
    last_keepalive: u64,
}

impl Liveness {
    pub fn initiator(rtt: u64, now: u64) -> Self {
        Self {
            initiator: true,
            state: State::Active,
            rtt: Some(rtt),
            keepalive: keepalive_interval(rtt),
            last_inbound: now,
            last_outbound: now,
            last_keepalive: now,
        }
    }

    pub fn responder(now: u64, hops: u8) -> Self {
        Self {
            initiator: false,
            state: State::Handshake {
                since: now,
                deadline: now.saturating_add(handshake_timeout(hops)),
            },
            rtt: None,
            keepalive: KEEPALIVE_MAX,
            last_inbound: now,
            last_outbound: now,
            last_keepalive: now,
        }
    }

    pub fn rtt(&self) -> Option<u64> {
        self.rtt
    }

    pub fn keepalive(&self) -> u64 {
        self.keepalive
    }

    pub fn last_inbound(&self) -> u64 {
        self.last_inbound
    }

    pub fn is_stale(&self) -> bool {
        matches!(self.state, State::Stale { .. })
    }

    pub fn teardown_at(&self) -> Option<u64> {
        match self.state {
            State::Handshake { deadline, .. } => Some(deadline),
            State::Stale { close_at } => Some(close_at),
            State::Active => None,
        }
    }

    pub fn on_inbound(&mut self, now: u64) {
        self.last_inbound = self.last_inbound.max(now);
        if self.is_stale() {
            self.state = State::Active;
        }
    }

    pub fn on_outbound(&mut self, now: u64) {
        self.last_outbound = self.last_outbound.max(now);
    }

    pub fn on_rtt(&mut self, reported: u64, now: u64) {
        if self.initiator {
            return;
        }
        let measured = match self.state {
            State::Handshake { since, .. } => now.saturating_sub(since),
            _ => 0,
        };
        let rtt = measured.max(reported);
        self.rtt = Some(rtt);
        self.keepalive = keepalive_interval(rtt);
        self.state = State::Active;
        self.last_inbound = self.last_inbound.max(now);
    }

    pub fn on_keepalive(&mut self, payload: &[u8], now: u64) -> bool {
        match (self.initiator, payload) {
            (true, [KEEPALIVE_RESPONSE]) => {
                self.on_inbound(now);
                false
            }
            (false, [KEEPALIVE_REQUEST]) => {
                self.on_inbound(now);
                if now >= self.last_outbound.saturating_add(self.keepalive) {
                    self.last_outbound = now;
                    self.last_keepalive = now;
                    true
                } else {
                    false
                }
            }
            _ => false,
        }
    }

    pub fn next_due(&self) -> u64 {
        match self.state {
            State::Handshake { deadline, .. } => deadline,
            State::Stale { close_at } => close_at,
            State::Active => {
                let interval = self.keepalive;
                let stale = self
                    .last_inbound
                    .saturating_add(interval.saturating_mul(STALE_FACTOR));
                if !self.initiator {
                    return stale;
                }
                let quiet = self
                    .last_inbound
                    .min(self.last_outbound)
                    .saturating_add(interval);
                let keepalive = self.last_keepalive.saturating_add(interval).max(quiet);
                keepalive.min(stale)
            }
        }
    }

    pub fn poll(&mut self, now: u64) -> Option<Due> {
        match self.state {
            State::Handshake { deadline, .. } => (now >= deadline).then_some(Due::HandshakeTimeout),
            State::Stale { close_at } => (now >= close_at).then_some(Due::Teardown),
            State::Active => {
                let interval = self.keepalive;
                let quiet_in = now >= self.last_inbound.saturating_add(interval);
                let quiet_out = now >= self.last_outbound.saturating_add(interval);
                if !quiet_in && !quiet_out {
                    return None;
                }
                let mut due = None;
                if self.initiator && now >= self.last_keepalive.saturating_add(interval) {
                    self.last_keepalive = now;
                    self.last_outbound = now;
                    due = Some(Due::Keepalive);
                }
                if now >= self.last_inbound.saturating_add(interval * STALE_FACTOR) {
                    let grace = self
                        .rtt
                        .unwrap_or(0)
                        .saturating_mul(KEEPALIVE_TIMEOUT_FACTOR)
                        .saturating_add(STALE_GRACE);
                    self.state = State::Stale {
                        close_at: now.saturating_add(grace),
                    };
                }
                due
            }
        }
    }
}

pub fn read_rtt(link: &Link, packet: &Packet) -> Option<u64> {
    let plain = link.decrypt(packet).ok()?;
    let seconds = match plain.as_slice() {
        [0xcb, rest @ ..] => f64::from_be_bytes(rest.try_into().ok()?),
        [0xca, rest @ ..] => f64::from(f32::from_be_bytes(rest.try_into().ok()?)),
        [0xcc, b] => f64::from(*b),
        [0xcd, rest @ ..] => f64::from(u16::from_be_bytes(rest.try_into().ok()?)),
        [b @ 0x00..=0x7f] => f64::from(*b),
        _ => return None,
    };
    (seconds.is_finite() && seconds >= 0.0).then_some((seconds * 1_000.0) as u64)
}

pub fn rtt_seconds(rtt: u64) -> f32 {
    rtt as f32 / 1_000.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keepalive_interval_follows_rns_and_clamps() {
        assert_eq!(keepalive_interval(0), KEEPALIVE_MIN);
        assert_eq!(keepalive_interval(50), 10_285);
        assert_eq!(keepalive_interval(1_750), KEEPALIVE_MAX);
        assert_eq!(keepalive_interval(u64::MAX), KEEPALIVE_MAX);
        assert_eq!(handshake_timeout(0), 366_000);
        assert_eq!(handshake_timeout(2), 378_000);
    }

    #[test]
    fn an_idle_initiator_sends_one_keepalive_per_interval() {
        let mut l = Liveness::initiator(0, 1_000);
        assert_eq!(l.poll(5_999), None);
        assert_eq!(l.poll(6_000), Some(Due::Keepalive));
        assert_eq!(l.poll(6_500), None);
        assert!(!l.on_keepalive(&[KEEPALIVE_RESPONSE], 6_010));
        assert_eq!(l.poll(10_999), None);
        assert_eq!(l.poll(11_000), Some(Due::Keepalive));
    }

    #[test]
    fn a_silent_peer_goes_stale_then_is_torn_down_after_the_grace() {
        let mut l = Liveness::initiator(100, 0);
        let k = l.keepalive();
        assert_eq!(k, 20_571);
        assert_eq!(l.poll(k), Some(Due::Keepalive));
        assert_eq!(l.poll(2 * k), Some(Due::Keepalive));
        assert!(l.is_stale());
        assert_eq!(l.teardown_at(), Some(2 * k + 5_400));
        assert_eq!(l.poll(2 * k + 5_399), None);
        assert_eq!(l.poll(2 * k + 5_400), Some(Due::Teardown));
    }

    #[test]
    fn polling_at_next_due_always_moves_the_link_on() {
        let mut initiator = Liveness::initiator(100, 0);
        let k = initiator.keepalive();
        assert_eq!(initiator.next_due(), k);
        initiator.on_inbound(k / 2);
        assert_eq!(initiator.next_due(), k, "outbound quiet still asks for one");
        assert_eq!(initiator.poll(k), Some(Due::Keepalive));
        assert_eq!(initiator.next_due(), 2 * k);
        assert_eq!(initiator.poll(2 * k), Some(Due::Keepalive));
        assert_eq!(
            initiator.next_due(),
            k / 2 + 2 * k,
            "stale before the next keepalive"
        );
        assert_eq!(initiator.poll(k / 2 + 2 * k), None);
        assert!(initiator.is_stale());
        assert_eq!(initiator.next_due(), initiator.teardown_at().unwrap());

        let mut responder = Liveness::responder(0, 0);
        assert_eq!(responder.next_due(), handshake_timeout(0));
        responder.on_rtt(0, 10);
        assert_eq!(responder.next_due(), 10 + 2 * KEEPALIVE_MIN);
        assert_eq!(responder.poll(10 + 2 * KEEPALIVE_MIN), None);
        assert!(responder.is_stale());
    }

    #[test]
    fn traffic_during_the_grace_revives_a_stale_link() {
        let mut l = Liveness::initiator(0, 0);
        let _ = l.poll(10_000);
        assert!(l.is_stale());
        l.on_inbound(12_000);
        assert!(!l.is_stale());
        assert_eq!(l.teardown_at(), None);
        assert_ne!(l.poll(15_000), Some(Due::Teardown));
        assert!(!l.is_stale());
    }

    #[test]
    fn a_responder_answers_requests_only_after_an_interval_of_its_own_silence() {
        let mut l = Liveness::responder(0, 0);
        l.on_rtt(0, 10);
        assert_eq!(l.keepalive(), KEEPALIVE_MIN);
        assert!(!l.on_keepalive(&[KEEPALIVE_REQUEST], 4_000));
        assert!(l.on_keepalive(&[KEEPALIVE_REQUEST], 5_000));
        assert!(!l.on_keepalive(&[KEEPALIVE_REQUEST], 9_000));
        assert!(l.on_keepalive(&[KEEPALIVE_REQUEST], 10_000));
        assert_eq!(l.poll(15_000), None);
    }

    #[test]
    fn each_role_ignores_the_keepalive_it_sends_itself() {
        let mut initiator = Liveness::initiator(0, 0);
        assert!(!initiator.on_keepalive(&[KEEPALIVE_REQUEST], 9_000));
        assert_eq!(initiator.last_inbound(), 0);
        let mut responder = Liveness::responder(0, 0);
        responder.on_rtt(0, 0);
        assert!(!responder.on_keepalive(&[KEEPALIVE_RESPONSE], 9_000));
        assert_eq!(responder.last_inbound(), 0);
        assert!(!responder.on_keepalive(&[KEEPALIVE_REQUEST, 0], 9_000));
    }

    #[test]
    fn a_responder_takes_the_larger_rtt_and_times_out_without_one() {
        let mut l = Liveness::responder(1_000, 0);
        l.on_rtt(30, 1_200);
        assert_eq!(l.rtt(), Some(200));
        let mut l = Liveness::responder(1_000, 0);
        l.on_rtt(900, 1_200);
        assert_eq!(l.rtt(), Some(900));

        let mut silent = Liveness::responder(1_000, 1);
        assert_eq!(silent.teardown_at(), Some(1_000 + 372_000));
        assert_eq!(silent.poll(372_999), None);
        assert_eq!(silent.poll(373_000), Some(Due::HandshakeTimeout));
    }
}
