use alloc::vec::Vec;

use heapless::Deque;
use heapless::index_map::FnvIndexMap;

use super::STREAM_MSGTYPE;
use super::window::{
    DEFAULT_MAX_TRIES, RTT_MEDIUM, RTT_SLOW, WINDOW_FLEXIBILITY, WINDOW_INITIAL, WINDOW_MAX,
    WINDOW_MAX_SLOW, WINDOW_MIN,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum ChannelError {
    RetriesExhausted {
        sequence: u16,
    },
}

pub const REORDER_MAX: usize = 256;

pub(super) struct Outstanding {
    pub(super) payload: Vec<u8>,
    pub(super) last_tx: u64,
    pub(super) deadline: u64,
    pub(super) tries: u8,
}

pub struct Channel<
    const WINDOW: usize = 64,
    const QUEUE: usize = 256,
    const REORDER: usize = REORDER_MAX,
> {
    pub(super) msgtype: u16,
    pub(super) window: u32,
    pub(super) window_max: u32,
    pub(super) window_min: u32,
    pub(super) window_flexibility: u32,
    pub(super) max_window: u32,
    pub(super) retx_timeout: u64,
    pub(super) dynamic: bool,
    pub(super) fast_rate_rounds: u32,
    pub(super) medium_rate_rounds: u32,
    pub(super) rtt: u64,
    pub(super) rtt_measured: bool,
    pub(super) max_tries: u8,
    pub(super) error: Option<ChannelError>,

    pub(super) outgoing: Deque<Vec<u8>, QUEUE>,
    pub(super) outstanding: FnvIndexMap<u16, Outstanding, WINDOW>,
    pub(super) send_next: u16,

    pub(super) recv_next: u16,
    pub(super) reorder: FnvIndexMap<u16, (u16, Vec<u8>), REORDER>,
    pub(super) inbox: Deque<(u16, Vec<u8>), QUEUE>,
}

impl<const WINDOW: usize, const QUEUE: usize, const REORDER: usize> Default
    for Channel<WINDOW, QUEUE, REORDER>
{
    fn default() -> Self {
        Self::new(STREAM_MSGTYPE)
    }
}

impl<const WINDOW: usize, const QUEUE: usize, const REORDER: usize>
    Channel<WINDOW, QUEUE, REORDER>
{
    pub fn new(msgtype: u16) -> Self {
        Self::with_initial_rtt(msgtype, RTT_MEDIUM)
    }

    pub fn with_initial_rtt(msgtype: u16, initial_rtt: u64) -> Self {
        Self::with_initial_rtt_and_max_window(msgtype, initial_rtt, WINDOW_MAX)
    }

    pub fn with_initial_rtt_and_max_window(
        msgtype: u16,
        initial_rtt: u64,
        max_window: u32,
    ) -> Self {
        let mut channel = Self::with_params(msgtype, max_window, 0);
        channel.start_window(initial_rtt);
        channel.dynamic = true;
        channel.rtt = initial_rtt;
        channel
    }

    fn start_window(&mut self, rtt: u64) {
        let (window, window_max, window_min, flexibility) = if rtt > RTT_SLOW {
            (1, 1, 1, 1)
        } else {
            (
                WINDOW_INITIAL,
                WINDOW_MAX_SLOW,
                WINDOW_MIN,
                WINDOW_FLEXIBILITY,
            )
        };
        let ceiling = self.max_window;
        self.window = window.min(ceiling);
        self.window_max = window_max.min(ceiling);
        self.window_min = window_min.min(ceiling);
        self.window_flexibility = flexibility;
    }

    pub fn with_params(msgtype: u16, window: u32, retx_timeout: u64) -> Self {
        let window = window.clamp(1, WINDOW_MAX.min(WINDOW as u32).max(1));
        Self {
            msgtype,
            window,
            window_max: window,
            window_min: window,
            window_flexibility: WINDOW_FLEXIBILITY,
            max_window: window,
            retx_timeout,
            dynamic: false,
            fast_rate_rounds: 0,
            medium_rate_rounds: 0,
            rtt: RTT_MEDIUM,
            rtt_measured: false,
            max_tries: DEFAULT_MAX_TRIES,
            error: None,
            outgoing: Deque::new(),
            outstanding: FnvIndexMap::new(),
            send_next: 0,
            recv_next: 0,
            reorder: FnvIndexMap::new(),
            inbox: Deque::new(),
        }
    }

    pub fn set_max_tries(&mut self, tries: u8) {
        self.max_tries = tries.max(1);
    }

    pub fn set_initial_rtt(&mut self, rtt: u64) {
        if self.dynamic && !self.rtt_measured {
            self.rtt = rtt;
            if self.send_next == 0 && self.outstanding.is_empty() {
                self.start_window(rtt);
            }
        }
    }

    pub fn error(&self) -> Option<ChannelError> {
        self.error
    }

    pub fn window(&self) -> u32 {
        self.window
    }

    pub fn rtt(&self) -> u64 {
        self.rtt
    }

    pub fn send(&mut self, payload: Vec<u8>) -> Result<(), Vec<u8>> {
        if self.error.is_some() {
            return Err(payload);
        }
        self.outgoing.push_back(payload)
    }

    pub fn send_room(&self) -> usize {
        QUEUE - self.outgoing.len()
    }

    pub fn send_idle(&self) -> bool {
        self.error.is_none() && self.outgoing.is_empty() && self.outstanding.is_empty()
    }

    pub fn in_flight(&self) -> usize {
        self.outstanding.len()
    }
}
