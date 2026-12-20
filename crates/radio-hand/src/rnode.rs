use selvage::kiss;

mod pending;

pub use pending::{PREAMBLE_SYMBOLS, Pending, SYNC_WORD};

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

pub const RSSI_OFFSET: i16 = 157;

pub const FW_VERSION: [u8; 2] = [0x01, 0x56];

pub const PLATFORM: u8 = 0x70;
pub const MCU: u8 = 0x71;

pub const MAX_FRAME: usize = 508;

pub const MAX_AIR_FRAME: usize = selvage::MAX_RADIO_FRAME_LEN;

pub const DEFRAME_BUF: usize = MAX_FRAME + 1;

pub type Deframer = kiss::Deframer<DEFRAME_BUF>;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Command<'a> {
    Detect(u8),
    FirmwareVersion,
    Platform,
    Mcu,
    Frequency(u32),
    Bandwidth(u32),
    TxPower(u8),
    SpreadingFactor(u8),
    CodingRate(u8),
    RadioState(bool),
    AirtimeLock {
        long: bool,
        centi: u16,
    },
    Leave,
    Ready,
    Data(&'a [u8]),
    Unhandled(u8),
}

pub fn decode(frame: &[u8]) -> Option<Command<'_>> {
    let (&command, payload) = frame.split_first()?;
    let byte = || payload.first().copied();
    let half = || {
        let bytes: [u8; 2] = payload.get(..2)?.try_into().ok()?;
        Some(u16::from_be_bytes(bytes))
    };
    let word = || {
        let bytes: [u8; 4] = payload.get(..4)?.try_into().ok()?;
        Some(u32::from_be_bytes(bytes))
    };
    Some(match command {
        cmd::DETECT => Command::Detect(byte().unwrap_or(0)),
        cmd::FW_VERSION => Command::FirmwareVersion,
        cmd::PLATFORM => Command::Platform,
        cmd::MCU => Command::Mcu,
        cmd::FREQUENCY => match word() {
            Some(hz) => Command::Frequency(hz),
            None => Command::Unhandled(command),
        },
        cmd::BANDWIDTH => match word() {
            Some(hz) => Command::Bandwidth(hz),
            None => Command::Unhandled(command),
        },
        cmd::TXPOWER => match byte() {
            Some(dbm) => Command::TxPower(dbm),
            None => Command::Unhandled(command),
        },
        cmd::SF => match byte() {
            Some(sf) => Command::SpreadingFactor(sf),
            None => Command::Unhandled(command),
        },
        cmd::CR => match byte() {
            Some(cr) => Command::CodingRate(cr),
            None => Command::Unhandled(command),
        },
        cmd::RADIO_STATE => Command::RadioState(byte() == Some(1)),
        cmd::ST_ALOCK | cmd::LT_ALOCK => match half() {
            Some(centi) => Command::AirtimeLock {
                long: command == cmd::LT_ALOCK,
                centi,
            },
            None => Command::Unhandled(command),
        },
        cmd::LEAVE => Command::Leave,
        cmd::READY => Command::Ready,
        cmd::DATA => Command::Data(payload),
        other => Command::Unhandled(other),
    })
}

pub type Payload = heapless::Vec<u8, 4>;

pub fn answer(command: &Command<'_>) -> Option<(u8, Payload)> {
    let one = |byte: u8| Payload::from_slice(&[byte]).unwrap_or_default();
    let four = |word: u32| Payload::from_slice(&word.to_be_bytes()).unwrap_or_default();
    Some(match *command {
        Command::Detect(magic) if magic == DETECT_REQ => (cmd::DETECT, one(DETECT_RESP)),
        Command::Detect(_) => return None,
        Command::FirmwareVersion => (
            cmd::FW_VERSION,
            Payload::from_slice(&FW_VERSION).unwrap_or_default(),
        ),
        Command::Platform => (cmd::PLATFORM, one(PLATFORM)),
        Command::Mcu => (cmd::MCU, one(MCU)),
        Command::Frequency(hz) => (cmd::FREQUENCY, four(hz)),
        Command::Bandwidth(hz) => (cmd::BANDWIDTH, four(hz)),
        Command::TxPower(dbm) => (cmd::TXPOWER, one(dbm)),
        Command::SpreadingFactor(sf) => (cmd::SF, one(sf)),
        Command::CodingRate(cr) => (cmd::CR, one(cr)),
        Command::AirtimeLock { long, .. } => (
            if long { cmd::LT_ALOCK } else { cmd::ST_ALOCK },
            Payload::from_slice(&[0, 0]).unwrap_or_default(),
        ),
        Command::RadioState(_)
        | Command::Data(_)
        | Command::Leave
        | Command::Ready
        | Command::Unhandled(_) => return None,
    })
}

pub mod error {
    pub const TX_FAILED: u8 = 0x02;
    pub const MODEM_TIMEOUT: u8 = 0x06;
}

pub fn tx_error(code: u8) -> Option<u8> {
    match code {
        selvage::TX_RADIO_FAULT => Some(error::TX_FAILED),
        selvage::TX_TIMEOUT => Some(error::MODEM_TIMEOUT),
        _ => None,
    }
}

pub fn encode(command: u8, payload: &[u8], out: &mut [u8]) -> Option<usize> {
    kiss::encode_pair_into(&[command], payload, out)
}

pub const fn encoded_max(payload_len: usize) -> usize {
    2 * (payload_len + 1) + 2
}

pub fn rssi_wire(dbm: i16) -> u8 {
    (dbm + RSSI_OFFSET).clamp(0, 255) as u8
}

pub fn snr_wire(db: i16) -> u8 {
    db.saturating_mul(4).clamp(-128, 127) as i8 as u8
}

#[cfg(test)]
mod tests;
