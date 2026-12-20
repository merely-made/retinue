#![cfg_attr(doctest, doc = include_str!("../tests/doctests.md"))]
#![forbid(unsafe_code)]

pub mod control;
pub mod management;

mod config;
mod error;
mod event;
mod held;
mod station;

pub use config::{
    DEFAULT_RESOURCE_TIMEOUT, DEFAULT_TX_POWER_DBM, Radio, StationConfig, StationRadioConfig,
    profile,
};
pub use error::Error;
pub use event::{Event, Peer, Sent};
pub use station::Station;

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use retinue::identity::PrivateIdentity;

    use super::station::radio_resource_config;
    use super::*;

    #[test]
    fn station_config_requires_a_caller_supplied_identity() {
        let identity = PrivateIdentity::from_secret_bytes(&[0x41; 64]);
        let config = StationConfig::new("COM6", "bench", identity.clone());

        assert_eq!(config.port, "COM6");
        assert_eq!(config.name, "bench");
        assert_eq!(config.resource_timeout, DEFAULT_RESOURCE_TIMEOUT);
        assert_eq!(config.identity.public().hash(), identity.public().hash());
    }

    #[test]
    fn radio_resource_policy_is_profile_derived_and_single_turn() {
        let params = tulle::lora::LoRaParams::try_from(profile(250_000)).unwrap();
        let timeout = Duration::from_secs(75);
        let config = radio_resource_config(&params, timeout);

        assert_eq!(config.timeout, timeout);
        assert_eq!(
            config.retry_interval,
            tulle::pacing::resource_retry(&params, false)
        );
        assert_eq!(config.request_window, 1);
    }

    #[test]
    fn radio_modes_parse_and_default_to_the_family_protocol() {
        assert_eq!(Radio::parse("phy"), Some(Radio::Phy));
        assert_eq!(Radio::parse("rnode"), Some(Radio::Rnode));
        assert_eq!(Radio::parse("meshtastic"), None);
        assert_eq!(Radio::default(), Radio::Phy);
    }

    #[test]
    fn the_trunk_profile_is_the_familys_own_air() {
        let profile = profile(250_000);
        assert_eq!(profile.sync_word, 0x12);
        assert_eq!(profile.preamble_symbols, 16);
        assert_eq!(profile.spreading_factor, 8);
        assert_eq!(profile.coding_rate_denominator, 5);
        assert!(profile.explicit_header && profile.crc && !profile.invert_iq);
    }
}
