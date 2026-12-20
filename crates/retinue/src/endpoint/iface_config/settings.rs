use core::time::Duration;

use crate::announce_admission::AnnounceIngressPolicy;
use crate::ifac::Ifac;
use crate::node::InterfaceMode;

use super::super::iface_policy::{AnnounceRate, IfacePolicy, PathRequestPolicy};
use super::super::interface::InterfaceId;
use super::super::runtime::Endpoint;
use super::{Keys, RnsConfigError};

#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct InterfaceSettings {
    pub mode: InterfaceMode,
    pub ifac: Option<Ifac>,
    pub bitrate: Option<u64>,
    pub announce_cap: Option<u8>,
    pub outgoing: bool,
    pub ingress: Option<AnnounceIngressPolicy>,
    pub announce_rate: Option<AnnounceRate>,
    pub gravity: i16,
    pub path_requests: PathRequestPolicy,
    pub announces_from_internal: bool,
    pub announces_to_internal: bool,
    pub bootstrap_only: bool,
}

fn mode(value: &str) -> Option<InterfaceMode> {
    Some(match value.to_lowercase().as_str() {
        "full" => InterfaceMode::Full,
        "access_point" | "accesspoint" | "ap" => InterfaceMode::AccessPoint,
        "pointtopoint" | "ptp" => InterfaceMode::PointToPoint,
        "roaming" => InterfaceMode::Roaming,
        "boundary" => InterfaceMode::Boundary,
        "gateway" | "gw" => InterfaceMode::Gateway,
        "internal" => InterfaceMode::Internal,
        _ => return None,
    })
}

impl InterfaceSettings {
    pub(super) fn from_keys(keys: &Keys<'_>, ifac_default: usize) -> Result<Self, RnsConfigError> {
        let mode = keys
            .str("interface_mode")
            .or_else(|| keys.str("mode"))
            .and_then(mode)
            .unwrap_or_default();

        let set = |key| keys.str(key).filter(|v| !v.is_empty() && *v != "None");
        let name = set("network_name").or_else(|| set("networkname"));
        let pass = set("pass_phrase").or_else(|| set("passphrase"));
        let bits = keys.ranged::<u32>("ifac_size", |b| b >= 8)?;
        let ifac = Ifac::from_config_bits(name, pass, bits, ifac_default).map_err(|error| {
            RnsConfigError::Ifac {
                interface: keys.name.into(),
                error,
            }
        })?;

        let target = keys.ranged::<u64>("announce_rate_target", |t| t > 0)?;
        let grace = keys.ranged::<u16>("announce_rate_grace", |g| g >= 0)?;
        let penalty = keys.ranged::<u64>("announce_rate_penalty", |p| p >= 0)?;
        let announce_rate = target.map(|target| AnnounceRate {
            target: Duration::from_secs(target),
            grace: grace.unwrap_or(0),
            penalty: Duration::from_secs(penalty.unwrap_or(0)),
        });

        let defaults = PathRequestPolicy::default();
        let path_requests = PathRequestPolicy {
            recursive: keys.bool("recursive_prs")?.unwrap_or(defaults.recursive),
            egress_control: keys
                .bool("egress_control")?
                .unwrap_or(defaults.egress_control),
            egress_hz: keys.hz("ec_pr_freq")?.unwrap_or(defaults.egress_hz),
            burst_hz_new: keys
                .hz("ic_pr_burst_freq_new")?
                .unwrap_or(defaults.burst_hz_new),
            burst_hz: keys.hz("ic_pr_burst_freq")?.unwrap_or(defaults.burst_hz),
        };

        Ok(Self {
            mode,
            ifac,
            bitrate: keys.ranged::<u64>("bitrate", |b| b >= 5)?,
            announce_cap: keys
                .float("announce_cap")?
                .filter(|&c| c > 0.0 && c <= 100.0)
                .map(|c| c.round().max(1.0) as u8),
            outgoing: keys.bool("outgoing")?.unwrap_or(true),
            ingress: ingress(keys)?,
            announce_rate,
            gravity: keys.int("gravity")?.unwrap_or(0),
            path_requests,
            announces_from_internal: keys.bool("announces_from_internal")?.unwrap_or(true),
            announces_to_internal: keys.bool("announces_to_internal")?.unwrap_or(false),
            bootstrap_only: keys.bool("bootstrap_only")?.unwrap_or(false),
        })
    }

    pub fn iface_policy(&self) -> IfacePolicy {
        let defaults = IfacePolicy::default();
        IfacePolicy {
            ingress: self.ingress,
            announce_rate: self.announce_rate,
            cap_percent: self.announce_cap.unwrap_or(defaults.cap_percent),
            bitrate_bps: self.bitrate,
            gravity: self.gravity,
            outgoing: self.outgoing,
            announces_from_internal: self.announces_from_internal,
            announces_to_internal: self.announces_to_internal,
            path_requests: self.path_requests,
        }
    }
}

fn ingress(keys: &Keys<'_>) -> Result<Option<AnnounceIngressPolicy>, RnsConfigError> {
    let mut policy = AnnounceIngressPolicy::default();
    let mut set = false;
    let mut apply = |value: Option<()>| set |= value.is_some();
    apply(keys.bool("ingress_control")?.map(|on| policy.enabled = on));
    apply(
        keys.int("ic_max_held_announces")?
            .map(|n| policy.held_capacity = n),
    );
    apply(
        keys.duration("ic_burst_hold", 1.0)?
            .map(|d| policy.burst_hold = d),
    );
    apply(
        keys.hz("ic_burst_freq_new")?
            .map(|hz| policy.new_interface_hz = hz),
    );
    apply(
        keys.hz("ic_burst_freq")?
            .map(|hz| policy.established_interface_hz = hz),
    );
    apply(
        keys.duration("ic_new_time", 1.0)?
            .map(|d| policy.new_interface_age = d),
    );
    apply(
        keys.duration("ic_burst_penalty", 1.0)?
            .map(|d| policy.burst_penalty = d),
    );
    apply(
        keys.duration("ic_held_release_interval", 1.0)?
            .map(|d| policy.held_release_interval = d),
    );
    Ok(set.then_some(policy))
}

impl Endpoint {
    pub fn apply_interface_settings(&self, id: InterfaceId, settings: &InterfaceSettings) -> bool {
        let applied = [
            self.set_interface_mode(id, settings.mode),
            self.set_interface_ingress_policy(id, settings.ingress),
            self.set_interface_announce_rate(id, settings.announce_rate),
            settings
                .announce_cap
                .is_none_or(|cap| self.set_announce_cap(id, cap)),
            self.set_interface_bitrate(id, settings.bitrate),
            self.set_interface_gravity(id, settings.gravity),
            self.set_interface_outgoing(id, settings.outgoing),
            self.set_interface_mode_flags(
                id,
                settings.announces_from_internal,
                settings.announces_to_internal,
            ),
            self.set_interface_path_request_policy(id, settings.path_requests),
        ];
        applied.iter().all(|&ok| ok)
    }
}
