use embassy_futures::select::{Either, select};
use embassy_time::{Duration, Instant, Ticker, Timer};
use lora_phy::mod_params::RadioError;
use lora_phy::mod_traits::RadioKind;
use lora_phy::{DelayNs, LoRa, RxMode};
use radio_face::{HostSnapshot, LedSignal, LocalStatus};
use selvage::PhyProfile;

use crate::channel::Event;
use crate::observation::owner::{CONTINUITY_RETUNE, CONTINUITY_SETTINGS, OwnerObservations};
use crate::observation::{RefusalReason, RequestKind};
use crate::region::Region;

mod air;
mod types;

pub use types::{
    AirDiag, BoardStore, CadObservation, CaptureArm, ChipDiagnostics, Face, NoStore, RadioFault,
    RadioState, Received, StoreFault,
};

pub struct Executive<'r, RK: RadioKind, DLY: DelayNs> {
    lora: &'r mut LoRa<RK, DLY>,
    radio: &'r mut RadioState,
    status: &'r mut LocalStatus,
    face: &'r Face,
    store: &'r mut dyn BoardStore,
    region: Region,
    listen_first: bool,
    duty_spent_ms: u64,
    duty_window_start: Option<Instant>,
    diag: AirDiag,
    diag_sink: Option<&'r mut AirDiag>,
    observations: Option<&'r mut OwnerObservations>,
}

impl<RK: RadioKind, DLY: DelayNs> Drop for Executive<'_, RK, DLY> {
    fn drop(&mut self) {
        if let Some(sink) = self.diag_sink.take() {
            *sink = self.diag;
        }
    }
}

impl<'r, RK: RadioKind, DLY: DelayNs> Executive<'r, RK, DLY> {
    pub fn new(
        lora: &'r mut LoRa<RK, DLY>,
        radio: &'r mut RadioState,
        status: &'r mut LocalStatus,
        face: &'r Face,
        store: &'r mut dyn BoardStore,
        region: Region,
    ) -> Self {
        Self {
            lora,
            radio,
            status,
            face,
            store,
            region,
            listen_first: false,
            duty_spent_ms: 0,
            duty_window_start: None,
            diag: AirDiag::default(),
            diag_sink: None,
            observations: None,
        }
    }

    pub fn attach_diag(&mut self, sink: &'r mut AirDiag) {
        self.diag = *sink;
        self.diag_sink = Some(sink);
    }

    pub fn region(&self) -> Region {
        self.region
    }

    pub fn duty_spent_ms(&self) -> u64 {
        self.duty_spent_ms
    }

    pub fn listen_first(&self) -> bool {
        self.listen_first
    }

    pub fn set_listen_first(&mut self, on: bool) {
        self.listen_first = on;
    }

    pub fn diag(&self) -> AirDiag {
        self.diag
    }

    pub fn profile(&self) -> PhyProfile {
        self.radio.profile
    }

    pub fn attach_observations(&mut self, observations: &'r mut OwnerObservations) {
        self.observations = Some(observations);
    }

    pub fn observations(&self) -> Option<&OwnerObservations> {
        self.observations.as_deref()
    }

    fn observation_uptime_ms() -> u64 {
        Instant::now().as_millis()
    }

    fn invalidate_observation(&mut self, reason: u8) {
        if let Some(observations) = self.observations.as_deref_mut() {
            observations.invalidate_hardware(Self::observation_uptime_ms(), reason);
        }
    }

    fn refuse_observation(
        &mut self,
        request: RequestKind,
        reason: RefusalReason,
        work: Option<u32>,
    ) {
        if let (Some(observations), Some(work)) = (self.observations.as_deref_mut(), work) {
            observations.refused(Self::observation_uptime_ms(), request, reason, work);
        }
    }

    pub fn note_wait(&mut self, frame: bool) {
        if frame {
            self.diag.wait_frames = self.diag.wait_frames.saturating_add(1);
        } else {
            self.diag.wait_beats = self.diag.wait_beats.saturating_add(1);
        }
    }

    pub fn note_scan_cad(&mut self, id: u8, activity: bool) {
        let Some(index) = id
            .checked_sub(1)
            .map(usize::from)
            .filter(|index| *index < 4)
        else {
            return;
        };
        let counter = if activity {
            &mut self.diag.scan_cad_hits[index]
        } else {
            &mut self.diag.scan_cad_misses[index]
        };
        *counter = counter.saturating_add(1);
    }

    pub fn note_scan_capture(&mut self, id: u8, captured: bool) {
        let Some(index) = id
            .checked_sub(1)
            .map(usize::from)
            .filter(|index| *index < 4)
        else {
            return;
        };
        let counter = if captured {
            &mut self.diag.scan_rx_captures[index]
        } else {
            &mut self.diag.scan_rx_misses[index]
        };
        *counter = counter.saturating_add(1);
    }

    pub fn random(&mut self, out: &mut [u8]) -> Result<(), StoreFault> {
        self.store.random(out)
    }

    pub fn save_settings(
        &mut self,
        settings: &crate::settings::Settings,
    ) -> Result<(), StoreFault> {
        self.invalidate_observation(CONTINUITY_SETTINGS);
        self.store.save(settings)
    }

    pub fn status(&self) -> LocalStatus {
        *self.status
    }

    pub fn status_mut(&mut self) -> &mut LocalStatus {
        self.status
    }

    pub fn publish(&mut self, signal: LedSignal) {
        (self.face.publish)(*self.status, signal);
    }

    pub fn publish_host(&self, snapshot: HostSnapshot) {
        (self.face.publish_host)(snapshot);
    }

    pub fn request_rx(&mut self) {
        self.radio.prepare_rx = true;
    }

    pub async fn ensure_rx(&mut self) -> Result<bool, RadioFault> {
        if !self.radio.prepare_rx {
            return Ok(false);
        }
        self.invalidate_observation(CONTINUITY_RETUNE);
        if self
            .lora
            .prepare_for_rx(RxMode::Continuous, &self.radio.modulation, &self.radio.rx)
            .await
            .is_err()
        {
            self.diag.rx_arm_failed = self.diag.rx_arm_failed.saturating_add(1);
            self.invalidate_observation(CONTINUITY_RETUNE);
            return Err(RadioFault);
        }
        if self.lora.rx_arm().await.is_err() {
            self.diag.rx_arm_failed = self.diag.rx_arm_failed.saturating_add(1);
            self.invalidate_observation(CONTINUITY_RETUNE);
            return Err(RadioFault);
        }
        self.diag.rx_armed = self.diag.rx_armed.saturating_add(1);
        self.radio.prepare_rx = false;
        let profile = self.radio.profile;
        if let Some(observations) = self.observations.as_deref_mut() {
            observations.listening_started(Self::observation_uptime_ms(), 0, profile);
        }
        Ok(true)
    }

    pub async fn wait_rx_irq(&mut self) -> Result<(), RadioFault> {
        self.lora.wait_for_irq().await.map_err(|_| {
            self.diag.rx_err = self.diag.rx_err.saturating_add(1);
            self.radio.prepare_rx = true;
            self.invalidate_observation(CONTINUITY_RETUNE);
            RadioFault
        })
    }

    pub async fn collect(&mut self, buffer: &mut [u8]) -> Result<Option<Received>, RadioFault> {
        match self.lora.rx_collect(&self.radio.rx, buffer).await {
            Ok((len, status)) => {
                self.diag.rx_ok = self.diag.rx_ok.saturating_add(1);
                if let Some(observations) = self.observations.as_deref_mut() {
                    observations.rx_captured(
                        Self::observation_uptime_ms(),
                        self.radio.profile,
                        usize::from(len),
                        status.rssi,
                        status.snr,
                    );
                }
                Ok(Some(Received {
                    len: usize::from(len),
                    rssi: status.rssi,
                    snr: status.snr,
                }))
            }
            Err(RadioError::ReceivePending) => Ok(None),
            Err(RadioError::PayloadCrcError | RadioError::HeaderError) => {
                self.diag.rx_damaged = self.diag.rx_damaged.saturating_add(1);
                if let Some(observations) = self.observations.as_deref_mut() {
                    observations.rx_damaged(Self::observation_uptime_ms(), self.radio.profile);
                }
                Ok(None)
            }
            Err(_) => {
                self.diag.rx_err = self.diag.rx_err.saturating_add(1);
                self.radio.prepare_rx = true;
                self.invalidate_observation(CONTINUITY_RETUNE);
                Err(RadioFault)
            }
        }
    }

    pub async fn receive(&mut self, buffer: &mut [u8]) -> Result<Received, RadioFault> {
        loop {
            match self.lora.rx(&self.radio.rx, buffer).await {
                Ok((len, status)) => {
                    self.diag.rx_ok = self.diag.rx_ok.saturating_add(1);
                    if let Some(observations) = self.observations.as_deref_mut() {
                        observations.rx_captured(
                            Self::observation_uptime_ms(),
                            self.radio.profile,
                            usize::from(len),
                            status.rssi,
                            status.snr,
                        );
                    }
                    return Ok(Received {
                        len: usize::from(len),
                        rssi: status.rssi,
                        snr: status.snr,
                    });
                }
                Err(RadioError::PayloadCrcError | RadioError::HeaderError) => {
                    self.diag.rx_damaged = self.diag.rx_damaged.saturating_add(1);
                    if let Some(observations) = self.observations.as_deref_mut() {
                        observations.rx_damaged(Self::observation_uptime_ms(), self.radio.profile);
                    }
                }
                Err(_) => {
                    self.diag.rx_err = self.diag.rx_err.saturating_add(1);
                    self.radio.prepare_rx = true;
                    self.invalidate_observation(CONTINUITY_RETUNE);
                    return Err(RadioFault);
                }
            }
        }
    }

    pub async fn diagnostics<D: ChipDiagnostics<RK, DLY>>(&mut self, chip: &D) -> [u8; 7] {
        chip.read(self.lora).await
    }
}

pub struct Heartbeat {
    ticker: Option<Ticker>,
}

impl Heartbeat {
    pub fn new(interval: Option<Duration>) -> Self {
        Self {
            ticker: interval.map(Ticker::every),
        }
    }

    pub async fn next(&mut self, wake: Option<Instant>) -> Event<'static> {
        let beat = async {
            match &mut self.ticker {
                Some(ticker) => ticker.next().await,
                None => core::future::pending().await,
            }
        };
        let Some(at) = wake else {
            beat.await;
            return Event::Beat;
        };
        match select(beat, Timer::at(at)).await {
            Either::First(()) => Event::Beat,
            Either::Second(()) => Event::Wake,
        }
    }
}
