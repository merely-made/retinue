use std::time::Duration;

use tokio::time::Instant;

#[derive(Clone, Copy, Debug)]
pub struct ResourceTransferConfig {
    pub timeout: Duration,
    pub retry_interval: Duration,
    pub request_window: usize,
}

impl Default for ResourceTransferConfig {
    fn default() -> Self {
        Self {
            timeout: Duration::from_secs(30),
            retry_interval: Duration::from_millis(500),
            request_window: crate::resource::WINDOW_MAX,
        }
    }
}

pub(super) struct Pace {
    start: Instant,
    heard: Instant,
    idle: Duration,
}

impl Pace {
    pub(super) fn new(idle: Duration) -> Self {
        let start = Instant::now();
        Self {
            start,
            heard: start,
            idle,
        }
    }

    pub(super) fn now(&self) -> u64 {
        self.start.elapsed().as_millis().min(u128::from(u64::MAX)) as u64
    }

    pub(super) fn heard(&mut self) {
        self.heard = Instant::now();
    }

    pub(super) fn resume(&mut self, idle: Duration) {
        self.idle = idle;
        self.heard();
    }

    pub(super) fn wake(&self, deadline: Option<u64>) -> Instant {
        let idle = self.heard + self.idle;
        deadline
            .and_then(|at| self.start.checked_add(Duration::from_millis(at)))
            .map_or(idle, |at| at.min(idle))
    }

    pub(super) fn idle(&self) -> bool {
        self.heard.elapsed() >= self.idle
    }
}
