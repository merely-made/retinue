use lora_phy::mod_params::{ModulationParams, PacketParams};
use lora_phy::mod_traits::RadioKind;
use lora_phy::{DelayNs, LoRa};
use radio_face::{HostSnapshot, LedSignal, LocalStatus};
use selvage::PhyProfile;

pub struct RadioState {
    pub profile: PhyProfile,
    pub modulation: ModulationParams,
    pub tx: PacketParams,
    pub rx: PacketParams,
    pub tx_power_dbm: i32,
    pub prepare_rx: bool,
    pub front_end: crate::front_end::FrontEnd,
}

pub struct Face {
    pub publish: fn(LocalStatus, LedSignal),
    pub publish_host: fn(HostSnapshot),
}

#[allow(async_fn_in_trait)]
pub trait ChipDiagnostics<RK: RadioKind, DLY: DelayNs> {
    async fn read(&self, lora: &mut LoRa<RK, DLY>) -> [u8; 7];
}

pub trait BoardStore {
    fn random(&mut self, out: &mut [u8]) -> Result<(), StoreFault>;

    fn save(&mut self, settings: &crate::settings::Settings) -> Result<(), StoreFault>;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StoreFault {
    Unavailable,
    Write,
}

pub struct NoStore;

impl BoardStore for NoStore {
    fn random(&mut self, _out: &mut [u8]) -> Result<(), StoreFault> {
        Err(StoreFault::Unavailable)
    }

    fn save(&mut self, _settings: &crate::settings::Settings) -> Result<(), StoreFault> {
        Err(StoreFault::Unavailable)
    }
}

pub struct Received {
    pub len: usize,
    pub rssi: i16,
    pub snr: i16,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RadioFault;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CadObservation {
    pub apply_us: u64,
    pub retune_us: u64,
    pub cad_us: u64,
    pub activity: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CaptureArm {
    pub apply_us: u64,
    pub handoff_us: u64,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct AirDiag {
    pub rx_armed: u16,
    pub rx_arm_failed: u16,
    pub rx_ok: u16,
    pub rx_err: u16,
    pub rx_damaged: u16,
    pub tx_ok: u16,
    pub tx_err: u16,
    pub tx_no_region: u16,
    pub tx_over_duty: u16,
    pub cad_clear: u16,
    pub cad_busy: u16,
    pub tx_channel_busy: u16,
    pub cad_override: u16,
    pub cad_fault: u16,
    pub wait_beats: u16,
    pub wait_frames: u16,
    pub scan_cad_hits: [u16; 4],
    pub scan_cad_misses: [u16; 4],
    pub scan_rx_captures: [u16; 4],
    pub scan_rx_misses: [u16; 4],
}
