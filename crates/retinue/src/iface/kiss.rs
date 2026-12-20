use alloc::vec::Vec;

use super::beacon::Beacon;

pub const FEND: u8 = 0xC0;
pub const FESC: u8 = 0xDB;
pub const TFEND: u8 = 0xDC;
pub const TFESC: u8 = 0xDD;

pub mod cmd {
    pub const DATA: u8 = 0x00;
    pub const TXDELAY: u8 = 0x01;
    pub const P: u8 = 0x02;
    pub const SLOTTIME: u8 = 0x03;
    pub const TXTAIL: u8 = 0x04;
    pub const READY: u8 = 0x0F;
}

pub const HW_MTU: usize = 564;
pub const BITRATE_GUESS: u64 = 1_200;
pub const FLOW_UNLOCK_MS: u64 = 5_000;

pub fn encode(command: u8, payload: &[u8]) -> Vec<u8> {
    let mut out = alloc::vec![FEND, command];
    for &byte in payload {
        match byte {
            FEND => out.extend([FESC, TFEND]),
            FESC => out.extend([FESC, TFESC]),
            other => out.push(other),
        }
    }
    out.push(FEND);
    out
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TncConfig {
    pub preamble_ms: u32,
    pub txtail_ms: u32,
    pub persistence: u8,
    pub slottime_ms: u32,
    pub flow_control: bool,
}

impl Default for TncConfig {
    fn default() -> Self {
        Self {
            preamble_ms: 350,
            txtail_ms: 20,
            persistence: 64,
            slottime_ms: 20,
            flow_control: false,
        }
    }
}

#[derive(Debug)]
struct Deframer {
    limit: usize,
    command: Option<u8>,
    buf: Vec<u8>,
    escaped: bool,
    poisoned: bool,
    in_frame: bool,
}

impl Deframer {
    fn new(limit: usize) -> Self {
        Self {
            limit,
            command: None,
            buf: Vec::new(),
            escaped: false,
            poisoned: false,
            in_frame: false,
        }
    }

    fn push(&mut self, byte: u8) -> Option<(u8, Vec<u8>)> {
        if byte == FEND {
            let complete = self.in_frame && !self.poisoned;
            let command = self.command.filter(|_| complete);
            let frame = command.map(|c| (c, core::mem::take(&mut self.buf)));
            *self = Self::new(self.limit);
            self.in_frame = true;
            return frame;
        }
        if !self.in_frame || self.poisoned {
            return None;
        }
        if self.command.is_none() {
            self.command = Some(byte & 0x0F);
            return None;
        }
        let byte = match (core::mem::take(&mut self.escaped), byte) {
            (false, FESC) => {
                self.escaped = true;
                return None;
            }
            (false, other) => other,
            (true, TFEND) => FEND,
            (true, TFESC) => FESC,
            (true, _) => {
                self.poisoned = true;
                return None;
            }
        };
        if self.buf.len() == self.limit {
            self.poisoned = true;
        } else {
            self.buf.push(byte);
        }
        None
    }
}

#[derive(Debug)]
pub struct KissTnc {
    config: TncConfig,
    beacon: Option<Beacon>,
    deframer: Deframer,
    ready: bool,
    locked_at_ms: u64,
}

impl KissTnc {
    pub fn new(config: TncConfig, beacon: Option<Beacon>) -> Self {
        Self {
            config,
            beacon,
            deframer: Deframer::new(HW_MTU),
            ready: false,
            locked_at_ms: 0,
        }
    }

    pub fn startup(&mut self) -> Vec<u8> {
        let tenths = |ms: u32| u8::try_from(ms / 10).unwrap_or(u8::MAX);
        let c = self.config;
        self.ready = true;
        self.reset_partial();
        [
            (cmd::TXDELAY, tenths(c.preamble_ms)),
            (cmd::TXTAIL, tenths(c.txtail_ms)),
            (cmd::P, c.persistence),
            (cmd::SLOTTIME, tenths(c.slottime_ms)),
            (cmd::READY, 0x01),
        ]
        .iter()
        .flat_map(|&(command, value)| encode(command, &[value]))
        .collect()
    }

    pub fn with_frame_limit(mut self, limit: usize) -> Self {
        self.deframer = Deframer::new(limit);
        self
    }

    pub fn is_ready(&self) -> bool {
        self.ready
    }

    pub fn send(&mut self, packet: &[u8], now_ms: u64) -> Vec<u8> {
        if self.config.flow_control {
            self.ready = false;
            self.locked_at_ms = now_ms;
        }
        if let Some(beacon) = &mut self.beacon {
            beacon.on_tx(packet, now_ms);
        }
        encode(cmd::DATA, packet)
    }

    pub fn receive(&mut self, bytes: &[u8], packets: &mut Vec<Vec<u8>>) {
        for &byte in bytes {
            match self.deframer.push(byte) {
                Some((cmd::DATA, payload)) if !payload.is_empty() => packets.push(payload),
                Some((cmd::READY, _)) => self.ready = true,
                _ => {}
            }
        }
    }

    pub fn reset_partial(&mut self) {
        self.deframer = Deframer::new(self.deframer.limit);
    }

    pub fn poll(&mut self, now_ms: u64) -> Option<Vec<u8>> {
        if !self.ready && now_ms > self.locked_at_ms.saturating_add(FLOW_UNLOCK_MS) {
            self.ready = true;
        }
        if !self.ready {
            return None;
        }
        let payload = self.beacon.as_mut()?.take_due(now_ms)?;
        Some(self.send(&payload, now_ms))
    }

    pub fn wake_at_ms(&self) -> Option<u64> {
        if !self.ready {
            return Some(self.locked_at_ms.saturating_add(FLOW_UNLOCK_MS + 1));
        }
        self.beacon.as_ref()?.due_at_ms().map(|due| due + 1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    fn flow_controlled(beacon: Option<Beacon>) -> KissTnc {
        let config = TncConfig {
            flow_control: true,
            ..TncConfig::default()
        };
        let mut tnc = KissTnc::new(config, beacon);
        tnc.startup();
        tnc
    }

    #[test]
    fn startup_matches_rns_for_the_defaults() {
        let mut tnc = KissTnc::new(TncConfig::default(), None);
        let expected =
            [[1, 35], [4, 2], [2, 64], [3, 2], [0x0F, 1]].map(|[c, v]| [FEND, c, v, FEND]);
        assert_eq!(tnc.startup(), expected.concat());
        assert!(tnc.is_ready());
    }

    #[test]
    fn receive_masks_the_port_and_delivers_data_only() {
        let mut tnc = KissTnc::new(TncConfig::default(), None);
        let mut wire = encode(0x10, &[FEND, 1, FESC]);
        wire.extend(encode(cmd::TXDELAY, &[9]));
        wire.extend([FEND, 0x00, 7, FESC, 0x42, FEND]);
        let mut got = Vec::new();
        tnc.receive(&wire, &mut got);
        assert_eq!(got, vec![vec![FEND, 1, FESC]]);
    }

    #[test]
    fn oversize_and_partial_frames_are_dropped() {
        let mut tnc = KissTnc::new(TncConfig::default(), None);
        let mut got = Vec::new();
        tnc.receive(&encode(cmd::DATA, &[1; HW_MTU + 1]), &mut got);
        tnc.receive(&[FEND, 0x00, 5, 5], &mut got);
        tnc.reset_partial();
        tnc.receive(&[6, FEND], &mut got);
        assert!(got.is_empty());
        tnc.receive(&encode(cmd::DATA, &[2; HW_MTU]), &mut got);
        assert_eq!(got.len(), 1);
    }

    #[test]
    fn flow_control_holds_one_frame_until_ready_or_timeout() {
        let mut tnc = flow_controlled(None);
        tnc.send(b"one", 1_000);
        assert!(!tnc.is_ready());
        tnc.receive(&encode(cmd::READY, &[1]), &mut Vec::new());
        assert!(tnc.is_ready());
        tnc.send(b"two", 2_000);
        assert_eq!(tnc.wake_at_ms(), Some(7_001));
        assert_eq!((tnc.poll(7_000), tnc.is_ready()), (None, false));
        tnc.poll(7_001);
        assert!(tnc.is_ready(), "unlocked after 5 s");
    }

    #[test]
    fn beacon_waits_for_ready_and_does_not_repeat() {
        let beacon = Beacon::kiss(b"N0CALL", core::time::Duration::from_secs(3));
        let mut tnc = flow_controlled(Some(beacon));
        tnc.send(b"traffic", 0);
        assert_eq!(tnc.poll(3_001), None, "locked: the beacon waits");
        tnc.receive(&encode(cmd::READY, &[1]), &mut Vec::new());
        let id = tnc.poll(3_002).expect("beacon due");
        assert_eq!(id, encode(cmd::DATA, b"N0CALL\0\0\0\0\0\0\0\0\0"));
        tnc.receive(&encode(cmd::READY, &[1]), &mut Vec::new());
        assert_eq!(tnc.wake_at_ms(), None);
        assert_eq!(tnc.poll(60_000), None);
    }
}
