use std::sync::atomic::Ordering;
use std::time::Duration;

use crate::channel::StreamDecodeLimitError;

use super::interface::InterfaceId;
use super::runtime::Endpoint;

pub(super) const DEFAULT_RELIABLE_INITIAL_RTT_MS: u64 = 750;

pub(super) const DEFAULT_RELIABLE_MAX_WINDOW: u32 = crate::channel::WINDOW_MAX;

pub(super) const DEFAULT_LINK_MTU: u32 = crate::link::MAX_MTU;
const MIN_LINK_MTU: u32 = 247;

impl Endpoint {
    pub fn set_relay_jitter(&self, max: Duration) {
        let ms = max.as_millis().min(u128::from(u64::MAX)) as u64;
        self.shared.relay_jitter_ms.store(ms, Ordering::Relaxed);
    }

    pub fn set_reliable_initial_rtt(&self, rtt: Duration) {
        let millis = rtt.as_millis().clamp(1, u128::from(u64::MAX)) as u64;
        self.shared
            .reliable_initial_rtt_ms
            .store(millis, Ordering::Relaxed);
    }

    pub fn set_reliable_max_window(&self, frames: u32) {
        self.shared.reliable_max_window.store(
            frames.clamp(1, crate::channel::WINDOW_MAX),
            Ordering::Relaxed,
        );
    }

    pub fn set_reliable_decoded_frame_limit(
        &self,
        limit: usize,
    ) -> Result<(), StreamDecodeLimitError> {
        if limit == 0 || limit >= isize::MAX as usize {
            return Err(StreamDecodeLimitError::InvalidLimit);
        }
        self.shared
            .reliable_decoded_frame_limit
            .store(limit, Ordering::Relaxed);
        Ok(())
    }

    pub fn set_first_hop_airtime(&self, iface: InterfaceId, allowance: Duration) {
        let millis = allowance.as_millis().min(u128::from(u64::MAX)) as u64;
        let mut airtime = self.shared.first_hop_airtime_ms.lock().unwrap();
        if millis == 0 {
            airtime.remove(&iface);
        } else {
            airtime.insert(iface, millis);
        }
    }

    pub fn set_interface_link_mtu(&self, id: InterfaceId, ceiling: Option<u32>) -> bool {
        let mut interfaces = self.shared.interfaces.lock().unwrap();
        let Some(iface) = interfaces.iter_mut().find(|iface| iface.id == id) else {
            return false;
        };
        iface.link_mtu_ceiling = ceiling.map(|mtu| mtu.clamp(MIN_LINK_MTU, crate::link::MAX_MTU));
        true
    }

    pub fn set_link_mtu(&self, mtu: u32) {
        self.shared.link_mtu.store(
            mtu.clamp(MIN_LINK_MTU, crate::link::MAX_MTU),
            Ordering::Relaxed,
        );
    }
}
