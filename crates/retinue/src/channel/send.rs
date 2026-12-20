use alloc::vec::Vec;

use super::state::Outstanding;
use super::window::{
    FAST_RATE_THRESHOLD, RTT_FAST, RTT_MEDIUM, WINDOW_MAX, WINDOW_MAX_FAST, WINDOW_MAX_MEDIUM,
    WINDOW_MIN_LIMIT_FAST, WINDOW_MIN_LIMIT_MEDIUM, retx_timeout,
};
use super::{Channel, ChannelError, Envelope};

impl<const WINDOW: usize, const QUEUE: usize, const REORDER: usize>
    Channel<WINDOW, QUEUE, REORDER>
{
    pub fn poll_transmit(&mut self, now: u64) -> Vec<Envelope> {
        let mut out = Vec::new();
        if self.error.is_some() {
            return out;
        }

        let mut timeouts = 0u32;
        let mut exhausted = None;
        for (&seq, o) in &mut self.outstanding {
            if now < o.deadline {
                continue;
            }
            if o.tries >= self.max_tries {
                exhausted = Some(seq);
                break;
            }
            o.tries += 1;
            o.last_tx = now;
            o.deadline = 0;
            out.push(Envelope {
                msgtype: self.msgtype,
                sequence: seq,
                payload: o.payload.clone(),
            });
            timeouts += 1;
        }
        if let Some(sequence) = exhausted {
            self.fail(ChannelError::RetriesExhausted { sequence });
            return Vec::new();
        }
        if self.dynamic {
            for _ in 0..timeouts {
                if self.window > self.window_min {
                    self.window -= 1;
                    if self.window_max > self.window_min + self.window_flexibility {
                        self.window_max -= 1;
                    }
                }
            }
        }

        let oldest = self.oldest_outstanding();
        while (self.outstanding.len() as u32) < self.window
            && !self.outstanding.is_full()
            && u32::from(self.send_next.wrapping_sub(oldest)) < WINDOW_MAX
        {
            let Some(payload) = self.outgoing.pop_front() else {
                break;
            };
            let seq = self.send_next;
            self.send_next = self.send_next.wrapping_add(1);
            out.push(Envelope {
                msgtype: self.msgtype,
                sequence: seq,
                payload: payload.clone(),
            });
            let record = Outstanding {
                payload,
                last_tx: now,
                deadline: 0,
                tries: 1,
            };
            if let Err((_, unsent)) = self.outstanding.insert(seq, record) {
                self.send_next = self.send_next.wrapping_sub(1);
                out.pop();
                let _ = self.outgoing.push_front(unsent.payload);
                break;
            }
        }

        if !out.is_empty() {
            let in_flight = self.outstanding.len();
            let (dynamic, rtt, fixed) = (self.dynamic, self.rtt, self.retx_timeout);
            for o in self.outstanding.values_mut() {
                let timeout = if dynamic {
                    retx_timeout(rtt, o.tries, in_flight)
                } else {
                    fixed
                };
                o.deadline = o.deadline.max(o.last_tx.saturating_add(timeout));
            }
        }

        out
    }

    fn fail(&mut self, error: ChannelError) {
        self.error = Some(error);
        self.outstanding.clear();
        self.outgoing.clear();
    }

    fn oldest_outstanding(&self) -> u16 {
        self.outstanding
            .keys()
            .copied()
            .max_by_key(|&seq| self.send_next.wrapping_sub(seq))
            .unwrap_or(self.send_next)
    }

    pub fn on_proof(&mut self, sequence: u16, now: u64) {
        let Some(o) = self.outstanding.remove(&sequence) else {
            return;
        };
        if !self.dynamic {
            return;
        }
        if o.tries == 1 {
            let sample = now.saturating_sub(o.last_tx);
            self.rtt = if self.rtt_measured {
                (self.rtt * 7 + sample) / 8
            } else {
                sample
            };
            self.rtt_measured = true;
        }
        if self.window < self.window_max {
            self.window += 1;
        }
        let ceiling = self.max_window;
        if self.rtt > RTT_FAST {
            self.fast_rate_rounds = 0;
            if self.rtt > RTT_MEDIUM {
                self.medium_rate_rounds = 0;
            } else {
                self.medium_rate_rounds = self.medium_rate_rounds.saturating_add(1);
                if self.window_max < WINDOW_MAX_MEDIUM
                    && self.medium_rate_rounds == FAST_RATE_THRESHOLD
                {
                    self.window_max = WINDOW_MAX_MEDIUM.min(ceiling);
                    self.window_min = WINDOW_MIN_LIMIT_MEDIUM.min(ceiling);
                }
            }
        } else {
            self.fast_rate_rounds = self.fast_rate_rounds.saturating_add(1);
            if self.window_max < WINDOW_MAX_FAST && self.fast_rate_rounds == FAST_RATE_THRESHOLD {
                self.window_max = WINDOW_MAX_FAST.min(ceiling);
                self.window_min = WINDOW_MIN_LIMIT_FAST.min(ceiling);
            }
        }
    }
}
