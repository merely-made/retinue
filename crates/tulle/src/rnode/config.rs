use core::fmt;

use crate::lora::{LoRaParams, PhyChip};

pub mod cmd {
    pub const DATA: u8 = 0x00;
    pub const FREQUENCY: u8 = 0x01;
    pub const BANDWIDTH: u8 = 0x02;
    pub const TXPOWER: u8 = 0x03;
    pub const SF: u8 = 0x04;
    pub const CR: u8 = 0x05;
    pub const RADIO_STATE: u8 = 0x06;
    pub const DETECT: u8 = 0x08;
    pub const LEAVE: u8 = 0x0A;
    pub const ST_ALOCK: u8 = 0x0B;
    pub const LT_ALOCK: u8 = 0x0C;
    pub const READY: u8 = 0x0F;
    pub const STAT_RSSI: u8 = 0x23;
    pub const STAT_SNR: u8 = 0x24;
    pub const STAT_CHTM: u8 = 0x25;
    pub const STAT_PHYPRM: u8 = 0x26;
    pub const STAT_BAT: u8 = 0x27;
    pub const STAT_CSMA: u8 = 0x28;
    pub const STAT_TEMP: u8 = 0x29;
    pub const PLATFORM: u8 = 0x48;
    pub const MCU: u8 = 0x49;
    pub const FW_VERSION: u8 = 0x50;
    pub const RESET: u8 = 0x55;
    pub const ERROR: u8 = 0x90;
}

pub const DETECT_REQ: u8 = 0x73;
pub const DETECT_RESP: u8 = 0x46;
pub const RESET_MARKER: u8 = 0xF8;

pub const RSSI_OFFSET: i16 = 157;

pub(super) fn coding_rate_wire(p: &LoRaParams) -> u8 {
    use crate::lora::CodingRate::*;
    match p.coding_rate {
        Cr45 => 5,
        Cr46 => 6,
        Cr47 => 7,
        Cr48 => 8,
    }
}

pub const HW_MTU: usize = 508;
pub const FREQ_MIN: u32 = 137_000_000;
pub const FREQ_MAX: u32 = 3_000_000_000;
pub const MIN_FIRMWARE: (u8, u8) = (1, 52);
pub const FREQ_TOLERANCE_HZ: u32 = 100;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RNodeConfig {
    pub params: LoRaParams,
    pub st_alock: Option<u16>,
    pub lt_alock: Option<u16>,
    pub flow_control: bool,
    pub min_firmware: (u8, u8),
    pub chip: PhyChip,
}

impl RNodeConfig {
    pub fn new(params: LoRaParams) -> Self {
        Self {
            params,
            st_alock: None,
            lt_alock: None,
            flow_control: false,
            min_firmware: MIN_FIRMWARE,
            chip: PhyChip::default(),
        }
    }

    pub fn validate(&self) -> Result<(), ConfigError> {
        let p = &self.params;
        let checks = [
            (
                (FREQ_MIN..=FREQ_MAX).contains(&p.frequency_hz),
                ConfigError::Frequency,
            ),
            (p.tx_power_dbm <= 37, ConfigError::TxPower),
            (
                (7_800..=1_625_000).contains(&p.bandwidth_hz),
                ConfigError::Bandwidth,
            ),
            (
                (5..=12).contains(&p.spreading_factor),
                ConfigError::SpreadingFactor,
            ),
            (
                [self.st_alock, self.lt_alock]
                    .iter()
                    .flatten()
                    .all(|&a| a <= 10_000),
                ConfigError::AirtimeLimit,
            ),
        ];
        checks
            .into_iter()
            .find_map(|(ok, error)| (!ok).then_some(error))
            .map_or(Ok(()), Err)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConfigError {
    Frequency,
    TxPower,
    Bandwidth,
    SpreadingFactor,
    AirtimeLimit,
}

impl fmt::Display for ConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "invalid RNode {self:?} setting")
    }
}

impl std::error::Error for ConfigError {}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Reported {
    pub frequency_hz: Option<u32>,
    pub bandwidth_hz: Option<u32>,
    pub tx_power_dbm: Option<u8>,
    pub spreading_factor: Option<u8>,
    pub coding_rate: Option<u8>,
    pub radio_state: Option<u8>,
    pub st_alock: Option<u16>,
    pub lt_alock: Option<u16>,
}

impl Reported {
    pub(super) fn record(&mut self, command: u8, payload: &[u8]) -> bool {
        let byte = payload.first().copied();
        let word = payload
            .get(..4)
            .map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]));
        let half = payload.get(..2).map(|b| u16::from_be_bytes([b[0], b[1]]));
        match command {
            cmd::FREQUENCY => self.frequency_hz = word,
            cmd::BANDWIDTH => self.bandwidth_hz = word,
            cmd::TXPOWER => self.tx_power_dbm = byte,
            cmd::SF => self.spreading_factor = byte,
            cmd::CR => self.coding_rate = byte,
            cmd::RADIO_STATE => self.radio_state = byte,
            cmd::ST_ALOCK => self.st_alock = half,
            cmd::LT_ALOCK => self.lt_alock = half,
            _ => return false,
        }
        true
    }

    pub fn mismatch(&self, config: &RNodeConfig) -> Option<Mismatch> {
        let p = &config.params;
        let checks = [
            (
                self.frequency_hz
                    .is_some_and(|f| f.abs_diff(p.frequency_hz) <= FREQ_TOLERANCE_HZ),
                Mismatch::Frequency,
            ),
            (
                self.bandwidth_hz == Some(p.bandwidth_hz),
                Mismatch::Bandwidth,
            ),
            (self.tx_power_dbm == Some(p.tx_power_dbm), Mismatch::TxPower),
            (
                self.spreading_factor == Some(p.spreading_factor),
                Mismatch::SpreadingFactor,
            ),
            (
                self.coding_rate == Some(coding_rate_wire(p)),
                Mismatch::CodingRate,
            ),
            (self.radio_state == Some(1), Mismatch::RadioState),
        ];
        checks.into_iter().find_map(|(ok, m)| (!ok).then_some(m))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mismatch {
    Frequency,
    Bandwidth,
    TxPower,
    SpreadingFactor,
    CodingRate,
    RadioState,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeviceError {
    Fatal(u8),
    Recorded(u8),
}

impl DeviceError {
    pub const MEMORY_LOW: u8 = 0x05;
    pub const MODEM_TIMEOUT: u8 = 0x06;

    pub fn classify(code: u8) -> Self {
        match code {
            Self::MEMORY_LOW | Self::MODEM_TIMEOUT => Self::Recorded(code),
            _ => Self::Fatal(code),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fault {
    Mismatch(Mismatch),
    Firmware(u8, u8),
    Device(u8),
    Reset,
}

impl fmt::Display for Fault {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Mismatch(m) => write!(f, "RNode reported a {m:?} mismatch"),
            Self::Firmware(major, minor) => write!(f, "RNode firmware {major}.{minor} is too old"),
            Self::Device(code) => write!(f, "RNode hardware error 0x{code:02x}"),
            Self::Reset => write!(f, "RNode reset while online"),
        }
    }
}

impl std::error::Error for Fault {}
