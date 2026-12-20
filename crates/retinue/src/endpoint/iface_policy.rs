use std::time::Duration;

use crate::announce_admission::AnnounceIngressPolicy;

use super::interface::InterfaceId;
use super::runtime::Endpoint;
use super::shared::Shared;

const MINIMUM_BITRATE: u64 = 5;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AnnounceRate {
    pub target: Duration,
    pub grace: u16,
    pub penalty: Duration,
}

impl Default for AnnounceRate {
    fn default() -> Self {
        Self {
            target: Duration::from_secs(3600),
            grace: 5,
            penalty: Duration::ZERO,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PathRequestPolicy {
    pub recursive: bool,
    pub egress_control: bool,
    pub egress_hz: u64,
    pub burst_hz_new: u64,
    pub burst_hz: u64,
}

impl Default for PathRequestPolicy {
    fn default() -> Self {
        Self {
            recursive: false,
            egress_control: false,
            egress_hz: 5,
            burst_hz_new: 3,
            burst_hz: 8,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct IfacePolicy {
    pub ingress: Option<AnnounceIngressPolicy>,
    pub announce_rate: Option<AnnounceRate>,
    pub cap_percent: u8,
    pub bitrate_bps: Option<u64>,
    pub gravity: i16,
    pub outgoing: bool,
    pub announces_from_internal: bool,
    pub announces_to_internal: bool,
    pub path_requests: PathRequestPolicy,
}

impl Default for IfacePolicy {
    fn default() -> Self {
        Self {
            ingress: None,
            announce_rate: None,
            cap_percent: 2,
            bitrate_bps: None,
            gravity: 0,
            outgoing: true,
            announces_from_internal: true,
            announces_to_internal: false,
            path_requests: PathRequestPolicy::default(),
        }
    }
}

impl Shared {
    pub(super) fn iface_policy(&self, id: InterfaceId) -> IfacePolicy {
        let policies = self.iface_policies.lock().unwrap();
        policies.get(&id).copied().unwrap_or_default()
    }

    fn update_iface_policy(&self, id: InterfaceId, change: impl FnOnce(&mut IfacePolicy)) -> bool {
        let interfaces = self.interfaces.lock().unwrap();
        if !interfaces.iter().any(|iface| iface.id == id) {
            return false;
        }
        change(self.iface_policies.lock().unwrap().entry(id).or_default());
        true
    }
}

impl Endpoint {
    pub fn set_interface_ingress_policy(
        &self,
        id: InterfaceId,
        policy: Option<AnnounceIngressPolicy>,
    ) -> bool {
        self.shared.update_iface_policy(id, |p| p.ingress = policy)
    }

    pub fn set_interface_announce_rate(&self, id: InterfaceId, rate: Option<AnnounceRate>) -> bool {
        if rate.is_some_and(|r| r.target.is_zero()) {
            return false;
        }
        self.shared
            .update_iface_policy(id, |p| p.announce_rate = rate)
    }

    pub fn set_announce_cap(&self, id: InterfaceId, percent: u8) -> bool {
        (1..=100).contains(&percent)
            && self
                .shared
                .update_iface_policy(id, |p| p.cap_percent = percent)
    }

    pub fn set_interface_bitrate(&self, id: InterfaceId, bps: Option<u64>) -> bool {
        if bps.is_some_and(|b| b < MINIMUM_BITRATE) {
            return false;
        }
        self.shared.update_iface_policy(id, |p| p.bitrate_bps = bps)
    }

    pub fn set_interface_gravity(&self, id: InterfaceId, gravity: i16) -> bool {
        self.shared.update_iface_policy(id, |p| p.gravity = gravity)
    }

    pub fn set_interface_outgoing(&self, id: InterfaceId, outgoing: bool) -> bool {
        self.shared
            .update_iface_policy(id, |p| p.outgoing = outgoing)
    }

    pub fn set_interface_path_request_policy(
        &self,
        id: InterfaceId,
        policy: PathRequestPolicy,
    ) -> bool {
        self.shared
            .update_iface_policy(id, |p| p.path_requests = policy)
    }

    pub fn set_interface_mode_flags(
        &self,
        id: InterfaceId,
        from_internal: bool,
        to_internal: bool,
    ) -> bool {
        self.shared.update_iface_policy(id, |p| {
            p.announces_from_internal = from_internal;
            p.announces_to_internal = to_internal;
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::identity::PrivateIdentity;

    #[tokio::test]
    async fn setters_store_and_detach_forgets() {
        let ep = Endpoint::with_network_stamp_policy(
            PrivateIdentity::from_secret_bytes(&[0x51; 64]),
            crate::network_stamp::NetworkStampPolicy::rns_1_6_0(),
        );
        let id = ep.attach_interface().id();
        let rate = AnnounceRate::default();
        assert!(ep.set_interface_ingress_policy(id, Some(AnnounceIngressPolicy::default())));
        assert!(ep.set_interface_announce_rate(id, Some(rate)));
        assert!(ep.set_announce_cap(id, 10));
        assert!(ep.set_interface_bitrate(id, Some(1200)));
        assert!(ep.set_interface_gravity(id, -3));
        assert!(ep.set_interface_outgoing(id, false));
        assert!(ep.set_interface_mode_flags(id, false, true));
        let refused = [
            ep.set_announce_cap(id, 0),
            ep.set_announce_cap(id, 101),
            ep.set_interface_bitrate(id, Some(4)),
            ep.set_interface_announce_rate(
                id,
                Some(AnnounceRate {
                    target: Duration::ZERO,
                    ..rate
                }),
            ),
        ];
        assert_eq!(
            refused, [false; 4],
            "RNS's config parser refuses these values"
        );
        assert_eq!(
            ep.shared.iface_policy(id),
            IfacePolicy {
                ingress: Some(AnnounceIngressPolicy::default()),
                announce_rate: Some(rate),
                cap_percent: 10,
                bitrate_bps: Some(1200),
                gravity: -3,
                outgoing: false,
                announces_from_internal: false,
                announces_to_internal: true,
                path_requests: PathRequestPolicy::default(),
            }
        );

        ep.detach_interface(id);
        assert!(ep.shared.iface_policies.lock().unwrap().is_empty());
        assert_eq!(ep.shared.iface_policy(id), IfacePolicy::default());
        assert!(
            !ep.set_interface_gravity(id, 1),
            "a detached interface takes no policy"
        );
        assert!(ep.shared.iface_policies.lock().unwrap().is_empty());
    }
}
