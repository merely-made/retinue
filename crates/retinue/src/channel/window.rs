pub const WINDOW_INITIAL: u32 = 2;
pub const WINDOW_MIN: u32 = 2;
pub const WINDOW_MAX: u32 = 48;
pub const WINDOW_FLEXIBILITY: u32 = 4;

pub(super) const WINDOW_MAX_SLOW: u32 = 5;
pub(super) const WINDOW_MAX_MEDIUM: u32 = 12;
pub(super) const WINDOW_MAX_FAST: u32 = 48;
pub(super) const WINDOW_MIN_LIMIT_MEDIUM: u32 = 5;
pub(super) const WINDOW_MIN_LIMIT_FAST: u32 = 16;
pub(super) const RTT_FAST: u64 = 180;
pub(super) const RTT_MEDIUM: u64 = 750;
pub(super) const RTT_SLOW: u64 = 1450;
pub(super) const FAST_RATE_THRESHOLD: u32 = 10;

pub const DEFAULT_RETX_TIMEOUT: u64 = 4;

pub const DEFAULT_MAX_TRIES: u8 = 5;

const RETX_RTT_FLOOR: u64 = 25;

pub(super) fn retx_timeout(rtt: u64, tries: u8, outstanding: usize) -> u64 {
    let backoff = u32::from(tries.clamp(1, DEFAULT_MAX_TRIES) - 1);
    let base = (rtt.saturating_mul(5) / 2).max(RETX_RTT_FLOOR);
    base.saturating_mul(2 * outstanding as u64 + 3)
        .saturating_mul(3u64.pow(backoff))
        / (2u64 << backoff)
}
