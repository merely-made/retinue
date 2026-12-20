use crate::resource::WINDOW_MAX;

pub const WINDOW_INITIAL: usize = 4;
const WINDOW_MIN: usize = 2;
pub const WINDOW_MAX_SLOW: usize = 10;
pub const WINDOW_MAX_VERY_SLOW: usize = 4;
const WINDOW_FLEXIBILITY: usize = 4;
pub const FAST_RATE_THRESHOLD: u8 = (WINDOW_MAX_SLOW - WINDOW_INITIAL - 2) as u8;
const VERY_SLOW_RATE_THRESHOLD: u8 = 2;
pub const RATE_FAST: u64 = 50_000 / 8;
pub const RATE_VERY_SLOW: u64 = 2_000 / 8;
const HANDSHAKE_BYTES: u64 = 287;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WindowCarry {
    pub window: usize,
    pub rate: Option<u64>,
}

fn per_second(bytes: u64, ms: u64) -> u64 {
    bytes.saturating_mul(1_000) / ms.max(1)
}

#[derive(Clone, Debug)]
pub(super) struct Window {
    size: usize,
    min: usize,
    max: usize,
    ceiling: usize,
    fast_rounds: u8,
    very_slow_rounds: u8,
    requested_at: Option<u64>,
    request_bytes: usize,
    answered: bool,
    responded: bool,
    received: u64,
    received_at_request: u64,
    rtt: Option<u64>,
    rate: Option<u64>,
    carried_rate: Option<u64>,
}

impl Window {
    pub(super) fn new(ceiling: usize, carry: Option<WindowCarry>) -> Self {
        let ceiling = ceiling.clamp(1, WINDOW_MAX);
        let carry = carry.unwrap_or_default();
        Self {
            size: if carry.window > 0 {
                carry.window
            } else {
                WINDOW_INITIAL
            },
            min: WINDOW_MIN,
            max: WINDOW_MAX_SLOW,
            ceiling,
            fast_rounds: 0,
            very_slow_rounds: 0,
            requested_at: None,
            request_bytes: 0,
            answered: false,
            responded: false,
            received: 0,
            received_at_request: 0,
            rtt: None,
            rate: None,
            carried_rate: carry.rate,
        }
    }

    pub(super) fn size(&self) -> usize {
        self.size.min(self.ceiling)
    }

    pub(super) fn max(&self) -> usize {
        self.max.min(self.ceiling)
    }

    pub(super) fn responded(&self) -> bool {
        self.responded
    }

    pub(super) fn on_request(&mut self, now: u64, bytes: usize) {
        self.requested_at = Some(now);
        self.request_bytes = bytes;
        self.answered = false;
        self.received_at_request = self.received;
    }

    pub(super) fn on_part(
        &mut self,
        now: u64,
        link_rtt: u64,
        packet_len: usize,
        payload_len: usize,
    ) {
        self.received += payload_len as u64;
        let Some(sent) = self.requested_at.filter(|_| !self.answered) else {
            return;
        };
        self.answered = true;
        self.responded = true;
        let measured = now.saturating_sub(sent);
        self.rtt = Some(match self.rtt {
            None => link_rtt,
            Some(rtt) if measured < rtt => measured.max(rtt - rtt / 20),
            Some(rtt) => measured.min(rtt + rtt / 20),
        });
        let rate = per_second((packet_len + self.request_bytes) as u64, measured);
        self.count_fast(rate);
    }

    pub(super) fn on_round(&mut self, now: u64) {
        if self.size < self.max {
            self.size += 1;
            if self.size - self.min > WINDOW_FLEXIBILITY - 1 {
                self.min += 1;
            }
        }
        let Some(sent) = self.requested_at else {
            return;
        };
        let rate = per_second(
            self.received - self.received_at_request,
            now.saturating_sub(sent),
        );
        self.rate = Some(rate);
        self.received_at_request = self.received;
        self.count_fast(rate);
        if self.fast_rounds == 0
            && rate < RATE_VERY_SLOW
            && self.very_slow_rounds < VERY_SLOW_RATE_THRESHOLD
        {
            self.very_slow_rounds += 1;
            if self.very_slow_rounds == VERY_SLOW_RATE_THRESHOLD {
                self.max = WINDOW_MAX_VERY_SLOW;
            }
        }
    }

    fn count_fast(&mut self, rate: u64) {
        if rate > RATE_FAST && self.fast_rounds < FAST_RATE_THRESHOLD {
            self.fast_rounds += 1;
            if self.fast_rounds == FAST_RATE_THRESHOLD {
                self.max = WINDOW_MAX;
            }
        }
    }

    pub(super) fn on_timeout(&mut self) {
        if self.size > self.min {
            self.size -= 1;
            if self.max > self.min {
                self.max -= 1;
                if self.max.saturating_sub(self.size) > WINDOW_FLEXIBILITY - 1 {
                    self.max -= 1;
                }
            }
        }
    }

    pub(super) fn expected_rate(&self, link_rtt: u64) -> u64 {
        self.rate
            .or(self.carried_rate)
            .unwrap_or_else(|| per_second(HANDSHAKE_BYTES, self.rtt.unwrap_or(link_rtt)))
            .max(1)
    }

    pub(super) fn carry(&self, link_rtt: u64) -> WindowCarry {
        WindowCarry {
            window: self.size(),
            rate: Some(self.expected_rate(link_rtt)),
        }
    }
}
