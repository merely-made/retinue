use alloc::boxed::Box;

use crate::resource::Advertisement;

mod cancel;
mod receiver;
mod segmented_receiver;
mod segmented_sender;
mod sender;
#[cfg(test)]
mod tests;
mod timing;
pub mod window;

pub use cancel::reject;
pub use receiver::ResourceReceiver;
pub use segmented_receiver::{DEFAULT_MAX_RESOURCE_SIZE, SegmentedReceiver};
pub use segmented_sender::{ResourceKind, SegmentedSender, segment_count};
pub use sender::ResourceSender;
pub use timing::{MAX_ADV_RETRIES, MAX_RETRIES, Timing};
pub use window::WindowCarry;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ResourceReceiveLimits {
    pub max_encoded_bytes: usize,
    pub max_decoded_bytes: usize,
}

impl Default for ResourceReceiveLimits {
    fn default() -> Self {
        Self {
            max_encoded_bytes: DEFAULT_MAX_RESOURCE_SIZE,
            max_decoded_bytes: DEFAULT_MAX_RESOURCE_SIZE,
        }
    }
}

pub const PROOF_CACHE_REQUESTS: u8 = 3;

pub const PROOF_CACHE_ANSWERS: u8 = PROOF_CACHE_REQUESTS + 2;

pub type AcceptHook = Box<dyn Fn(&Advertisement) -> bool + Send + Sync>;
