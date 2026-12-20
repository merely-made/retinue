use std::path::PathBuf;
use std::time::Duration;

use retinue::identity::PrivateIdentity;
use retinue::network_stamp::NetworkStampPolicy;
use tulle::PhyProfile;

use crate::management::DEFAULT_ANNOUNCE_HISTORY_BOUND;

pub const DEFAULT_RESOURCE_TIMEOUT: Duration = Duration::from_secs(120);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Radio {
    #[default]
    Phy,
    Rnode,
}

impl Radio {
    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "phy" => Some(Radio::Phy),
            "rnode" => Some(Radio::Rnode),
            _ => None,
        }
    }
}

#[derive(Clone, Debug)]
pub struct StationConfig {
    pub port: String,
    pub name: String,
    pub bandwidth_hz: u32,
    pub radio: Radio,
    pub tx_power_dbm: i8,
    pub announce_interval: Duration,
    pub announce_history_bound: usize,
    pub resource_timeout: Duration,
    pub identity: PrivateIdentity,
    pub network_stamps: NetworkStampPolicy,
    pub stamp_storage: Option<PathBuf>,
}

impl StationConfig {
    pub fn new(
        port: impl Into<String>,
        name: impl Into<String>,
        identity: PrivateIdentity,
    ) -> Self {
        Self {
            port: port.into(),
            name: name.into(),
            bandwidth_hz: 250_000,
            radio: Radio::Phy,
            tx_power_dbm: DEFAULT_TX_POWER_DBM,
            announce_interval: Duration::from_secs(30),
            announce_history_bound: DEFAULT_ANNOUNCE_HISTORY_BOUND,
            resource_timeout: DEFAULT_RESOURCE_TIMEOUT,
            identity,
            network_stamps: NetworkStampPolicy::default(),
            stamp_storage: None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StationRadioConfig {
    pub port: String,
    pub bandwidth_hz: u32,
    pub radio: Radio,
    pub announce_interval: Duration,
    pub announce_history_bound: usize,
}

impl From<&StationConfig> for StationRadioConfig {
    fn from(config: &StationConfig) -> Self {
        Self {
            port: config.port.clone(),
            bandwidth_hz: config.bandwidth_hz,
            radio: config.radio,
            announce_interval: config.announce_interval,
            announce_history_bound: config.announce_history_bound,
        }
    }
}

pub const DEFAULT_TX_POWER_DBM: i8 = 17;

pub fn profile(bandwidth_hz: u32) -> PhyProfile {
    PhyProfile {
        frequency_hz: 906_875_000,
        bandwidth_hz,
        spreading_factor: 8,
        coding_rate_denominator: 5,
        preamble_symbols: 16,
        sync_word: 0x12,
        explicit_header: true,
        crc: true,
        invert_iq: false,
        tx_power_dbm: DEFAULT_TX_POWER_DBM,
    }
}
