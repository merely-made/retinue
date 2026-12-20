use std::collections::VecDeque;

use crate::kiss;
use crate::lora::LoRaParams;
use crate::modem::{Modem, ModemError, ModemEvent};

mod config;
mod stats;

use config::coding_rate_wire;
pub use config::{
    ConfigError, DETECT_REQ, DETECT_RESP, DeviceError, FREQ_MAX, FREQ_MIN, FREQ_TOLERANCE_HZ,
    Fault, HW_MTU, MIN_FIRMWARE, Mismatch, RESET_MARKER, RNodeConfig, RSSI_OFFSET, Reported, cmd,
};
pub use stats::{Battery, ChannelStats, CsmaStats, PhyStats, Telemetry, bitrate, quality};

pub struct RNode {
    config: RNodeConfig,
    deframer: kiss::Deframer,
    outbound: Vec<u8>,
    events: VecDeque<ModemEvent>,
    detected: bool,
    online: bool,
    ready: bool,
    fw_version: Option<(u8, u8)>,
    reported: Reported,
    pending_rssi: Option<i16>,
    pending_snr: Option<f32>,
    last_error: Option<Vec<u8>>,
    fault: Option<Fault>,
    telemetry: Telemetry,
    telemetry_changed: bool,
}

impl RNode {
    pub fn new(params: LoRaParams) -> Self {
        Self::with_config(RNodeConfig::new(params))
    }

    pub fn with_config(config: RNodeConfig) -> Self {
        RNode {
            config,
            deframer: kiss::Deframer::new(1 + HW_MTU),
            outbound: Vec::new(),
            events: VecDeque::new(),
            detected: false,
            online: false,
            ready: true,
            fw_version: None,
            reported: Reported::default(),
            pending_rssi: None,
            pending_snr: None,
            last_error: None,
            fault: None,
            telemetry: Telemetry::default(),
            telemetry_changed: false,
        }
    }

    pub fn config(&self) -> &RNodeConfig {
        &self.config
    }

    fn queue_cmd(&mut self, command: u8, payload: &[u8]) {
        let frame = [&[command][..], payload].concat();
        self.outbound.extend_from_slice(&kiss::encode(&frame));
    }

    pub fn start(&mut self) {
        self.detected = false;
        self.online = false;
        self.ready = true;
        self.reported = Reported::default();
        self.keepalive();
        self.queue_config();
    }

    pub fn keepalive(&mut self) {
        use kiss::FEND;
        self.outbound.extend_from_slice(&[
            FEND,
            cmd::DETECT,
            DETECT_REQ,
            FEND,
            cmd::FW_VERSION,
            0x00,
            FEND,
            cmd::PLATFORM,
            0x00,
            FEND,
            cmd::MCU,
            0x00,
            FEND,
        ]);
    }

    pub fn reopen(&mut self) {
        let telemetry = std::mem::take(&mut self.telemetry);
        *self = Self::with_config(self.config);
        self.telemetry = telemetry;
    }

    fn queue_config(&mut self) {
        let p = self.config.params;
        self.queue_cmd(cmd::FREQUENCY, &p.frequency_hz.to_be_bytes());
        self.queue_cmd(cmd::BANDWIDTH, &p.bandwidth_hz.to_be_bytes());
        self.queue_cmd(cmd::TXPOWER, &[p.tx_power_dbm]);
        self.queue_cmd(cmd::SF, &[p.spreading_factor]);
        self.queue_cmd(cmd::CR, &[coding_rate_wire(&p)]);
        if let Some(limit) = self.config.st_alock {
            self.queue_cmd(cmd::ST_ALOCK, &limit.to_be_bytes());
        }
        if let Some(limit) = self.config.lt_alock {
            self.queue_cmd(cmd::LT_ALOCK, &limit.to_be_bytes());
        }
        self.queue_cmd(cmd::RADIO_STATE, &[0x01]);
    }

    pub fn leave(&mut self) {
        self.online = false;
        self.queue_cmd(cmd::RADIO_STATE, &[0x00]);
        self.queue_cmd(cmd::LEAVE, &[0xFF]);
    }

    pub fn take_outbound(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.outbound)
    }

    pub fn on_serial(&mut self, bytes: &[u8]) {
        let mut frames = Vec::new();
        self.deframer.push(bytes, &mut frames);
        for frame in frames {
            self.on_frame(&frame);
        }
    }

    pub fn reset_partial(&mut self) {
        self.deframer.reset();
    }

    fn on_frame(&mut self, frame: &[u8]) {
        let Some((&command, payload)) = frame.split_first() else {
            return;
        };
        let byte = payload.first().copied();
        if self.reported.record(command, payload) {
            match command {
                cmd::RADIO_STATE => self.on_radio_state(),
                cmd::SF | cmd::CR | cmd::BANDWIDTH => self.on_echoed_modulation(),
                _ => {}
            }
            return;
        }
        if self.telemetry.record(command, payload) {
            self.telemetry_changed = true;
            return;
        }
        match command {
            cmd::DETECT => self.detected = byte == Some(DETECT_RESP),
            cmd::FW_VERSION => {
                if let [major, minor, ..] = *payload {
                    self.fw_version = Some((major, minor));
                    if (major, minor) < self.config.min_firmware {
                        self.fault.get_or_insert(Fault::Firmware(major, minor));
                    }
                }
            }
            cmd::READY => self.ready = true,
            cmd::RESET if byte == Some(RESET_MARKER) && self.online => {
                self.online = false;
                self.fault.get_or_insert(Fault::Reset);
            }
            cmd::STAT_RSSI => self.pending_rssi = byte.map(|raw| raw as i16 - RSSI_OFFSET),
            cmd::STAT_SNR => self.pending_snr = byte.map(|raw| raw as i8 as f32 / 4.0),
            cmd::DATA => self.events.push_back(ModemEvent::Received {
                frame: payload.to_vec(),
                rssi_dbm: self.pending_rssi.take().unwrap_or(0),
                snr_db: self.pending_snr.take().unwrap_or(0.0),
            }),
            cmd::ERROR => {
                if let Some(DeviceError::Fatal(code)) = byte.map(DeviceError::classify) {
                    self.online = false;
                    self.fault.get_or_insert(Fault::Device(code));
                }
                self.last_error = Some(payload.to_vec());
            }
            _ => {}
        }
    }

    fn on_echoed_modulation(&mut self) {
        let r = &self.reported;
        if let (Some(sf), Some(cr @ 5..=8), Some(bw)) =
            (r.spreading_factor, r.coding_rate, r.bandwidth_hz)
        {
            let bps = bitrate(sf, cr, bw);
            if self.telemetry.bitrate != Some(bps) {
                self.telemetry.bitrate = Some(bps);
                self.telemetry_changed = true;
            }
        }
    }

    fn on_radio_state(&mut self) {
        let was = self.online;
        self.online = false;
        if self.reported.radio_state != Some(1) {
            return;
        }
        match self.reported.mismatch(&self.config) {
            Some(mismatch) => {
                self.fault.get_or_insert(Fault::Mismatch(mismatch));
            }
            None => {
                self.online = true;
                if !was {
                    self.events.push_back(ModemEvent::ChannelClear);
                }
            }
        }
    }

    pub fn is_detected(&self) -> bool {
        self.detected
    }

    pub fn is_online(&self) -> bool {
        self.online
    }

    pub fn fw_version(&self) -> Option<(u8, u8)> {
        self.fw_version
    }

    pub fn reported(&self) -> &Reported {
        &self.reported
    }

    pub fn telemetry(&self) -> &Telemetry {
        &self.telemetry
    }

    pub fn take_telemetry_changed(&mut self) -> bool {
        std::mem::take(&mut self.telemetry_changed)
    }

    pub fn take_fault(&mut self) -> Option<Fault> {
        self.fault.take()
    }

    pub fn is_flow_locked(&self) -> bool {
        !self.ready
    }

    pub fn release(&mut self) {
        self.ready = true;
    }

    pub fn last_error(&self) -> Option<&[u8]> {
        self.last_error.as_deref()
    }

    pub fn take_last_error(&mut self) -> Option<Vec<u8>> {
        self.last_error.take()
    }
}

impl Modem for RNode {
    fn params(&self) -> LoRaParams {
        self.config.params
    }

    fn set_params(&mut self, params: LoRaParams) -> Result<(), ModemError> {
        self.config.params = params;
        self.queue_config();
        Ok(())
    }

    fn max_frame_len(&self) -> usize {
        HW_MTU
    }

    fn enqueue(&mut self, frame: &[u8]) -> Result<core::time::Duration, ModemError> {
        if frame.len() > HW_MTU {
            return Err(ModemError::TooLong { max: HW_MTU });
        }
        if !self.online || !self.ready {
            return Err(ModemError::Busy);
        }
        self.ready = !self.config.flow_control;
        self.queue_cmd(cmd::DATA, frame);
        Ok(self
            .config
            .params
            .time_on_air_on(self.config.chip, frame.len()))
    }

    fn poll(&mut self) -> Option<ModemEvent> {
        self.events.pop_front()
    }
}

#[cfg(test)]
mod tests;
