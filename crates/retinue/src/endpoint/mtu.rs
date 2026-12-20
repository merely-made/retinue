use core::sync::atomic::Ordering;

use crate::link::{self, LinkTrailer};
use crate::packet::{MTU, Packet};

use super::interface::InterfaceId;
use super::shared::Shared;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum HwMtu {
    #[default]
    Protocol,
    Fixed(usize),
    Auto {
        bitrate: u64,
    },
}

pub const fn autoconfig_mtu(bitrate: u64) -> usize {
    const TABLE: [(u64, usize); 10] = [
        (1_000_000_000, 524_288),
        (750_000_000, 262_144),
        (400_000_000, 131_072),
        (200_000_000, 65_536),
        (100_000_000, 32_768),
        (10_000_000, 16_384),
        (5_000_000, 8_192),
        (2_000_000, 4_096),
        (1_000_000, 2_048),
        (62_500, 1_024),
    ];
    let mut i = 0;
    while i < TABLE.len() {
        if bitrate >= TABLE[i].0 {
            return TABLE[i].1;
        }
        i += 1;
    }
    MTU
}

impl HwMtu {
    pub fn mtu(self) -> usize {
        match self {
            Self::Protocol => MTU,
            Self::Fixed(mtu) => mtu,
            Self::Auto { bitrate } => autoconfig_mtu(bitrate),
        }
    }

    pub(super) fn checked(self) -> std::io::Result<Self> {
        if self.mtu() < MTU || self.mtu() > link::MAX_MTU as usize {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "hardware MTU is below the protocol MTU or past what a link can signal",
            ));
        }
        Ok(self)
    }

    pub fn signalled(self) -> bool {
        !matches!(self, Self::Protocol)
    }

    pub(super) fn frame_limit(self, max_frame_len: usize, overhead: usize) -> usize {
        let limit = self.mtu() + overhead;
        match self {
            Self::Auto { .. } => limit,
            _ => max_frame_len.min(limit),
        }
    }
}

pub(super) fn link_request_mtu(shared: &Shared, iface: InterfaceId, pkt: &Packet) -> u32 {
    let requested = pkt
        .payload
        .get(link::LINK_KEYS_LEN..)
        .and_then(|bytes| <&[u8; link::TRAILER_LEN]>::try_from(bytes).ok())
        .and_then(|trailer| LinkTrailer::decode(trailer).ok())
        .map(|trailer| trailer.mtu)
        .filter(|&mtu| mtu != 0)
        .map_or(MTU as u32, |mtu| mtu.max(crate::node::MIN_LOGICAL_MTU));
    let ceiling = shared.link_mtu.load(Ordering::Relaxed);
    requested
        .min(ceiling)
        .min(shared.link_mtu_on(iface).unwrap_or(MTU as u32))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn autoconfig_follows_rns_table() {
        assert_eq!(autoconfig_mtu(10_000_000), 16_384);
        assert_eq!(autoconfig_mtu(100_000_000), 32_768);
        assert_eq!(autoconfig_mtu(1_000_000_000), 524_288);
        assert_eq!(autoconfig_mtu(62_500), 1_024);
        assert_eq!(autoconfig_mtu(62_499), MTU);
        assert_eq!(autoconfig_mtu(0), MTU);
    }

    #[test]
    fn frame_limits_per_policy() {
        assert_eq!(HwMtu::Protocol.frame_limit(564, 16), 516);
        assert_eq!(HwMtu::Protocol.frame_limit(255, 8), 255);
        assert_eq!(HwMtu::Fixed(1196).frame_limit(usize::MAX, 16), 1212);
        assert_eq!(HwMtu::Fixed(1196).frame_limit(1000, 0), 1000);
        let tcp = HwMtu::Auto {
            bitrate: 10_000_000,
        };
        assert_eq!(tcp.frame_limit(crate::iface::hdlc::MAX_FRAME, 16), 16_400);
        assert!(tcp.signalled() && !HwMtu::Protocol.signalled());
    }
}
