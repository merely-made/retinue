use selvage::PhyProfile;

use super::Command;

pub const SYNC_WORD: u8 = 0x12;

pub const PREAMBLE_SYMBOLS: u16 = 8;

#[derive(Clone, Copy, Debug, Default)]
pub struct Pending {
    frequency_hz: Option<u32>,
    bandwidth_hz: Option<u32>,
    tx_power_dbm: Option<u8>,
    spreading_factor: Option<u8>,
    coding_rate: Option<u8>,
}

impl Pending {
    pub const fn new() -> Self {
        Self {
            frequency_hz: None,
            bandwidth_hz: None,
            tx_power_dbm: None,
            spreading_factor: None,
            coding_rate: None,
        }
    }

    pub fn accept(&mut self, command: &Command<'_>) -> bool {
        match *command {
            Command::Frequency(hz) => self.frequency_hz = Some(hz),
            Command::Bandwidth(hz) => self.bandwidth_hz = Some(hz),
            Command::TxPower(dbm) => self.tx_power_dbm = Some(dbm),
            Command::SpreadingFactor(sf) => self.spreading_factor = Some(sf),
            Command::CodingRate(cr) => self.coding_rate = Some(cr),
            _ => return false,
        }
        true
    }

    pub fn profile(&self) -> Option<PhyProfile> {
        Some(PhyProfile {
            frequency_hz: self.frequency_hz?,
            bandwidth_hz: self.bandwidth_hz?,
            spreading_factor: self.spreading_factor?,
            coding_rate_denominator: self.coding_rate?,
            preamble_symbols: PREAMBLE_SYMBOLS,
            sync_word: SYNC_WORD,
            explicit_header: true,
            crc: true,
            invert_iq: false,
            tx_power_dbm: i8::try_from(self.tx_power_dbm?).unwrap_or(i8::MAX),
        })
    }
}
