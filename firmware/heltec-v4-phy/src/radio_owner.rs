use lora_phy::mod_traits::RadioKind;
use lora_phy::{DelayNs, LoRa, RxMode};
use radio_hand::control::{
    AbSlotStore, ConfigApplier, DurableConfig, FirstWriteStore, ManagementCarrier, QuietExit,
    QuietGuard, QuietWindow,
};
use radio_hand::executive::{AirDiag, Executive, Face, RadioFault, RadioState, Received};
use radio_hand::link::HostLink;
use radio_hand::observation::QuietCause;
use radio_hand::observation::owner::OwnerObservations;
use radio_hand::region::Region;
use radio_hand::settings::Settings;
use radio_hand::store::Slot;

use crate::{channels, control_store, power, store, wake_input};
mod applied;
#[cfg(feature = "node")]
mod node_lease;
#[cfg(feature = "node")]
pub use node_lease::NodeLeaseError;
mod quiet_store;

pub struct V4RadioOwner<RK: RadioKind, DLY: DelayNs> {
    lora: LoRa<RK, DLY>,
    radio: RadioState,
    local_status: radio_face::LocalStatus,
    face: Face,
    store: store::SettingsStore,
    settings: Option<Settings>,
    region: Region,
    boot_owner_available: bool,
    radio_service_started: bool,
    #[cfg(feature = "node")]
    receive_armed_once: bool,
    #[cfg(feature = "node")]
    in_force: node_lease::InForce,
    observations: Option<OwnerObservations>,
    diag: AirDiag,
}

pub(crate) struct V4BootOwner<'a, RK: RadioKind, DLY: DelayNs> {
    owner: &'a mut V4RadioOwner<RK, DLY>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RxSetupFault {
    Prepare,
    Arm,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum V4QuietPreflight {
    Ready,
    RadioWaitArmed,
    CompletedFramePending,
    ReceiveSetupOwed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum V4QuietError {
    NotReady(V4QuietPreflight),
    Standby,
    EntryIrqSettle,
    ExitIrqSettle,
    ResumeRx(RxSetupFault),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum V4ConfigError {
    PublicConfigurationInvalid,
    SealedCredentialsUnsupported,
    #[cfg_attr(feature = "node", allow(dead_code))]
    ResidentReticulumRelayUnsupported,
    UnsupportedManagementCarriers {
        requested_mask: u8,
    },
    ProfileRejected {
        code: u8,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum V4ExcursionError {
    Quiet(V4QuietError),
    Rejected { code: u8 },
    Controller(selvage::personality::ControllerError),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum V4FirstWriteStoreError {
    Control(control_store::ControlError),
    Pending(crate::commissioning_store::PendingStoreError),
}

const LOCAL_WIRED_USB_MASK: u8 = 1 << (ManagementCarrier::Usb as u8);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum V4ProfileApplyResult {
    Accepted,
    SafeRefusal,
    ResetRequired,
}

const fn classify_profile_apply_result(code: u8) -> V4ProfileApplyResult {
    match code {
        selvage::CONFIG_ACCEPTED => V4ProfileApplyResult::Accepted,
        selvage::CONFIG_UNSUPPORTED | selvage::CONFIG_OUT_OF_REGION => {
            V4ProfileApplyResult::SafeRefusal
        }
        _ => V4ProfileApplyResult::ResetRequired,
    }
}

const fn classify_quiet_preflight(
    radio_wait_armed: bool,
    dio1_high: bool,
    receive_setup_owed: bool,
) -> V4QuietPreflight {
    if radio_wait_armed {
        V4QuietPreflight::RadioWaitArmed
    } else if dio1_high {
        V4QuietPreflight::CompletedFramePending
    } else if receive_setup_owed {
        V4QuietPreflight::ReceiveSetupOwed
    } else {
        V4QuietPreflight::Ready
    }
}

pub(crate) fn first_write_configuration_feasible(
    configuration: &DurableConfig,
) -> Result<(), V4ConfigError> {
    configuration
        .public
        .validate()
        .map_err(|_| V4ConfigError::PublicConfigurationInvalid)?;
    if !configuration.sealed_credentials.is_empty() {
        return Err(V4ConfigError::SealedCredentialsUnsupported);
    }
    let transport = configuration.public.reticulum_transport();
    if !cfg!(feature = "node") && (transport.relay_announces || transport.relay_packets) {
        return Err(V4ConfigError::ResidentReticulumRelayUnsupported);
    }
    let requested_mask = configuration.public.enabled_management_carriers().mask();
    if requested_mask != LOCAL_WIRED_USB_MASK {
        return Err(V4ConfigError::UnsupportedManagementCarriers { requested_mask });
    }
    Ok(())
}

struct ResetLatch {
    armed: bool,
}

impl ResetLatch {
    const fn armed() -> Self {
        Self { armed: true }
    }

    const fn needs_reset(&self) -> bool {
        self.armed
    }

    fn complete(&mut self) {
        self.armed = false;
    }
}

struct ResetOnDrop {
    latch: ResetLatch,
}

impl ResetOnDrop {
    const fn armed() -> Self {
        Self {
            latch: ResetLatch::armed(),
        }
    }

    fn complete(&mut self) {
        self.latch.complete();
    }
}

impl Drop for ResetOnDrop {
    fn drop(&mut self) {
        if self.latch.needs_reset() {
            esp_hal::system::software_reset();
        }
    }
}

pub struct V4QuietGuard<'a, RK: RadioKind, DLY: DelayNs> {
    owner: &'a mut V4RadioOwner<RK, DLY>,
    _awake: power::Awake,
    reset: ResetOnDrop,
    completed: bool,
}

impl<RK: RadioKind, DLY: DelayNs> V4RadioOwner<RK, DLY> {
    pub fn profile(&self) -> selvage::PhyProfile {
        self.radio.profile
    }
    pub fn new(
        lora: LoRa<RK, DLY>,
        radio: RadioState,
        local_status: radio_face::LocalStatus,
        face: Face,
        store: store::SettingsStore,
        settings: Option<Settings>,
    ) -> Self {
        Self {
            lora,
            radio,
            local_status,
            face,
            store,
            settings,
            region: settings.map(|settings| settings.region).unwrap_or_default(),
            boot_owner_available: true,
            radio_service_started: false,
            #[cfg(feature = "node")]
            receive_armed_once: false,
            #[cfg(feature = "node")]
            in_force: node_lease::InForce::default(),
            observations: None,
            diag: AirDiag::default(),
        }
    }

    pub fn enable_observations(&mut self) {
        let mut boot = [0_u8; 8];
        self.observations = if self.store.fill_true_random(&mut boot).is_ok() {
            OwnerObservations::new(u64::from_be_bytes(boot)).ok()
        } else {
            None
        };
    }

    pub(crate) fn take_boot_owner(&mut self) -> Option<V4BootOwner<'_, RK, DLY>> {
        if !self.boot_owner_available || self.radio_service_started {
            return None;
        }
        self.close_boot_owner();
        Some(V4BootOwner { owner: self })
    }

    fn close_boot_owner(&mut self) {
        self.boot_owner_available = false;
    }

    pub fn executive(&mut self) -> Executive<'_, RK, DLY> {
        self.close_boot_owner();
        self.radio_service_started = true;
        let mut executive = Executive::new(
            &mut self.lora,
            &mut self.radio,
            &mut self.local_status,
            &self.face,
            &mut self.store,
            self.region,
        );
        if let Some(observations) = self.observations.as_mut() {
            executive.attach_observations(observations);
        }
        executive.attach_diag(&mut self.diag);
        executive
    }

    pub fn quiet_preflight(&self) -> V4QuietPreflight {
        classify_quiet_preflight(
            wake_input::radio_wake_armed(),
            wake_input::radio_is_high(),
            self.radio.prepare_rx,
        )
    }

    pub async fn ensure_rx(&mut self) -> Result<bool, RxSetupFault> {
        self.ensure_rx_inner(true).await
    }

    pub async fn apply_excursion_profile(
        &mut self,
        profile: &selvage::PhyProfile,
    ) -> Result<(), V4ExcursionError> {
        let mut guard = QuietWindow::enter(self)
            .await
            .map_err(V4ExcursionError::Quiet)?;
        let code = guard.owner.executive().apply_profile(profile).await;
        match classify_profile_apply_result(code) {
            V4ProfileApplyResult::Accepted => guard
                .finish()
                .await
                .map(|_| ())
                .map_err(V4ExcursionError::Quiet),
            V4ProfileApplyResult::SafeRefusal => {
                guard.finish().await.map_err(V4ExcursionError::Quiet)?;
                Err(V4ExcursionError::Rejected { code })
            }
            V4ProfileApplyResult::ResetRequired => esp_hal::system::software_reset(),
        }
    }

    pub fn excursion_profile_admitted(&self, profile: &selvage::PhyProfile) -> bool {
        self.region
            .profile()
            .is_some_and(|region| region.allows_frequency(profile.frequency_hz))
            && profile.validate().is_ok()
    }

    async fn ensure_rx_inner(&mut self, record_listening: bool) -> Result<bool, RxSetupFault> {
        self.close_boot_owner();
        self.radio_service_started = true;
        if !self.radio.prepare_rx {
            return Ok(false);
        }
        #[cfg(feature = "node")]
        {
            self.receive_armed_once = true;
        }
        if self
            .lora
            .prepare_for_rx(RxMode::Continuous, &self.radio.modulation, &self.radio.rx)
            .await
            .is_err()
        {
            return Err(RxSetupFault::Prepare);
        }
        if self.lora.rx_arm().await.is_err() {
            return Err(RxSetupFault::Arm);
        }
        self.radio.prepare_rx = false;
        if record_listening && let Some(observations) = self.observations.as_mut() {
            observations.listening_started(
                embassy_time::Instant::now().as_millis(),
                0,
                self.radio.profile,
            );
        }
        Ok(true)
    }

    pub async fn wait_rx_irq(&mut self) -> Result<(), RadioFault> {
        self.executive().wait_rx_irq().await
    }

    pub async fn collect(&mut self, buffer: &mut [u8]) -> Result<Option<Received>, RadioFault> {
        self.executive().collect(buffer).await
    }

    pub fn radio_online(&mut self) {
        self.local_status.radio = radio_face::RadioState::Online;
        self.local_status.fault = None;
        (self.face.publish)(self.local_status, radio_face::LedSignal::Idle);
    }

    pub fn radio_fault(&mut self, code: u8, message: &'static str) {
        self.local_status.radio = radio_face::RadioState::Fault;
        self.local_status.fault = Some(radio_face::Fault {
            code,
            message: radio_face::Text::from_truncated(message),
        });
        (self.face.publish)(self.local_status, radio_face::LedSignal::Idle);
    }

    pub fn note_radio_frame(&mut self, frame: &Received) {
        self.local_status.rx_frames = self.local_status.rx_frames.saturating_add(1);
        self.local_status.last_rx = Some(radio_face::RxSummary {
            frame_len: frame.len as u16,
            rssi_dbm: frame.rssi,
            snr_tenths_db: frame.snr.saturating_mul(10),
        });
        self.local_status.last_wake = radio_face::WakeSource::Radio;
        (self.face.publish)(self.local_status, radio_face::LedSignal::Activity);
    }

    pub fn note_host_activity(&mut self) {
        self.local_status.host = radio_face::HostState::Attached;
        self.local_status.last_wake = radio_face::WakeSource::Host;
        (self.face.publish)(self.local_status, radio_face::LedSignal::Idle);
    }

    #[cfg(feature = "rf-sleep-proof")]
    pub fn status(&self) -> radio_face::LocalStatus {
        self.local_status
    }

    #[cfg(feature = "rf-sleep-proof")]
    pub fn note_proof_tx(&mut self, frame_len: usize, sent: bool) {
        if sent {
            self.local_status.tx_frames = self.local_status.tx_frames.saturating_add(1);
            self.local_status.last_tx = radio_face::TxResult::Sent {
                frame_len: frame_len as u16,
            };
        } else {
            self.local_status.last_tx = radio_face::TxResult::Failed { code: 1 };
        }
        (self.face.publish)(self.local_status, radio_face::LedSignal::Activity);
    }

    #[cfg(feature = "rf-sleep-proof")]
    pub async fn proof_transmit(&mut self, frame: &[u8]) -> bool {
        self.close_boot_owner();
        self.radio_service_started = true;
        let sent = self
            .lora
            .prepare_for_tx(
                &self.radio.modulation,
                &mut self.radio.tx,
                self.radio.tx_power_dbm,
                frame,
            )
            .await
            .is_ok()
            && self.lora.tx().await.is_ok();
        self.radio.prepare_rx = true;
        sent
    }

    #[cfg_attr(feature = "host-uart-low-power", allow(dead_code))]
    pub(crate) fn fill_true_random(
        &mut self,
        out: &mut [u8],
    ) -> Result<(), radio_hand::executive::StoreFault> {
        self.store.fill_true_random(out)
    }

    pub async fn probe<L: HostLink>(
        &mut self,
        packet: &[u8],
        online: &[u8],
        identity_line: &[u8],
        host: &mut L,
    ) -> channels::Outcome {
        self.close_boot_owner();
        if packet == b"air\n" || packet == b"air\r\n" {
            use core::fmt::Write as _;
            let d = self.diag;
            let mut reply = radio_face::Text::<320>::empty();
            let _ = write!(
                &mut reply,
                "air uptime={}ms region={} armed={} armfail={} rxok={} rxerr={} rxbad={} \
                 txok={} txerr={} noregion={} overduty={} cadclear={} cadbusy={} cadgiveup={} \
                 cadover={} cadfault={} beats={} frames={}\r\n",
                embassy_time::Instant::now().as_millis(),
                self.region.name(),
                d.rx_armed,
                d.rx_arm_failed,
                d.rx_ok,
                d.rx_err,
                d.rx_damaged,
                d.tx_ok,
                d.tx_err,
                d.tx_no_region,
                d.tx_over_duty,
                d.cad_clear,
                d.cad_busy,
                d.tx_channel_busy,
                d.cad_override,
                d.cad_fault,
                d.wait_beats,
                d.wait_frames,
            );
            let _ = host.write_all(reply.as_str().as_bytes()).await;
            return channels::Outcome::Served;
        }
        if self.probe_applied(packet, host).await {
            return channels::Outcome::Served;
        }
        channels::probe(
            packet,
            online,
            identity_line,
            self.settings,
            &mut self.store,
            host,
        )
        .await
    }

    async fn apply_configuration(
        &mut self,
        configuration: &DurableConfig,
    ) -> Result<(), V4ConfigError> {
        first_write_configuration_feasible(configuration)?;

        let previous_region = self.region;
        self.region = configuration.public.region();
        let code = self
            .executive()
            .apply_profile(&configuration.public.requested_reticulum_phy())
            .await;
        match classify_profile_apply_result(code) {
            V4ProfileApplyResult::Accepted => {
                #[cfg(feature = "node")]
                self.in_force.applied(configuration);
                Ok(())
            }
            V4ProfileApplyResult::SafeRefusal => {
                self.region = previous_region;
                Err(V4ConfigError::ProfileRejected { code })
            }
            V4ProfileApplyResult::ResetRequired => {
                esp_hal::system::software_reset();
            }
        }
    }
}

impl<RK: RadioKind, DLY: DelayNs> AbSlotStore for V4BootOwner<'_, RK, DLY> {
    type Error = control_store::ControlError;

    fn read_slot(&mut self, slot: Slot, out: &mut [u8]) -> Result<(), Self::Error> {
        AbSlotStore::read_slot(&mut self.owner.store, slot, out)
    }

    fn erase_slot(&mut self, slot: Slot) -> Result<(), Self::Error> {
        AbSlotStore::erase_slot(&mut self.owner.store, slot)
    }

    fn program_slot(&mut self, slot: Slot, record: &[u8]) -> Result<(), Self::Error> {
        AbSlotStore::program_slot(&mut self.owner.store, slot, record)
    }
}

impl<RK: RadioKind, DLY: DelayNs> ConfigApplier for V4BootOwner<'_, RK, DLY> {
    type Error = V4ConfigError;

    async fn apply(&mut self, configuration: &DurableConfig) -> Result<(), Self::Error> {
        self.owner.apply_configuration(configuration).await
    }
}

impl<RK: RadioKind, DLY: DelayNs> V4BootOwner<'_, RK, DLY> {
    pub(crate) fn read_pending_slot(
        &mut self,
        slot: Slot,
        out: &mut [u8],
    ) -> Result<(), crate::commissioning_store::PendingStoreError> {
        self.owner.store.read_pending_slot(slot, out)
    }

    pub(crate) fn fill_commissioning_entropy(
        &mut self,
        out: &mut [u8],
    ) -> Result<(), radio_hand::executive::StoreFault> {
        self.owner.store.fill_true_random(out)
    }
}

impl<RK: RadioKind, DLY: DelayNs> FirstWriteStore for V4BootOwner<'_, RK, DLY> {
    type Error = V4FirstWriteStoreError;

    fn read_control(&mut self, slot: Slot, out: &mut [u8]) -> Result<(), Self::Error> {
        AbSlotStore::read_slot(self, slot, out).map_err(V4FirstWriteStoreError::Control)
    }

    fn erase_control(&mut self, slot: Slot) -> Result<(), Self::Error> {
        AbSlotStore::erase_slot(self, slot).map_err(V4FirstWriteStoreError::Control)
    }

    fn program_control(&mut self, slot: Slot, record: &[u8]) -> Result<(), Self::Error> {
        AbSlotStore::program_slot(self, slot, record).map_err(V4FirstWriteStoreError::Control)
    }

    fn read_pending(&mut self, slot: Slot, out: &mut [u8]) -> Result<(), Self::Error> {
        self.read_pending_slot(slot, out)
            .map_err(V4FirstWriteStoreError::Pending)
    }

    fn erase_pending(&mut self, slot: Slot) -> Result<(), Self::Error> {
        self.owner
            .store
            .erase_pending_slot(slot)
            .map_err(V4FirstWriteStoreError::Pending)
    }

    fn program_pending(&mut self, slot: Slot, record: &[u8]) -> Result<(), Self::Error> {
        self.owner
            .store
            .program_pending_slot(slot, record)
            .map_err(V4FirstWriteStoreError::Pending)
    }
}

impl<RK: RadioKind, DLY: DelayNs> QuietWindow for V4RadioOwner<RK, DLY> {
    type Error = V4QuietError;
    type StoreError = control_store::ControlError;
    type ApplyError = V4ConfigError;
    type Guard<'a>
        = V4QuietGuard<'a, RK, DLY>
    where
        Self: 'a;

    async fn enter(&mut self) -> Result<Self::Guard<'_>, Self::Error> {
        let preflight = self.quiet_preflight();
        if preflight != V4QuietPreflight::Ready {
            return Err(V4QuietError::NotReady(preflight));
        }

        let awake = power::Awake::new();
        let reset = ResetOnDrop::armed();

        self.lora
            .enter_standby()
            .await
            .map_err(|_| V4QuietError::Standby)?;
        self.lora
            .settle_irq_for_quiet_work()
            .await
            .map_err(|_| V4QuietError::EntryIrqSettle)?;

        self.radio.prepare_rx = true;
        if let Some(observations) = self.observations.as_mut() {
            observations.listening_stopped(embassy_time::Instant::now().as_millis(), 0);
            observations.quiet_started(
                embassy_time::Instant::now().as_millis(),
                QuietCause::Configuration,
            );
        }
        Ok(V4QuietGuard {
            owner: self,
            _awake: awake,
            reset,
            completed: false,
        })
    }
}

impl<RK: RadioKind, DLY: DelayNs> QuietGuard for V4QuietGuard<'_, RK, DLY> {
    type Error = V4QuietError;

    fn abort(&mut self) {
        if !self.completed {
            esp_hal::system::software_reset();
        }
    }

    async fn finish(&mut self) -> Result<QuietExit, Self::Error> {
        if self.completed {
            return Ok(QuietExit::Resumed);
        }

        self.owner
            .lora
            .settle_irq_for_quiet_work()
            .await
            .map_err(|_| V4QuietError::ExitIrqSettle)?;
        self.owner.radio.prepare_rx = true;
        self.owner
            .ensure_rx_inner(false)
            .await
            .map_err(V4QuietError::ResumeRx)?;

        if let Some(observations) = self.owner.observations.as_mut() {
            let now = embassy_time::Instant::now().as_millis();
            observations.quiet_stopped(now, QuietCause::Configuration);
            observations.listening_started(now, 0, self.owner.radio.profile);
        }

        self.completed = true;
        self.reset.complete();
        Ok(QuietExit::Resumed)
    }
}

impl<RK: RadioKind, DLY: DelayNs> Drop for V4QuietGuard<'_, RK, DLY> {
    fn drop(&mut self) {
        if !self.completed {
            esp_hal::system::software_reset();
        }
    }
}

impl<RK: RadioKind, DLY: DelayNs> ConfigApplier for V4QuietGuard<'_, RK, DLY> {
    type Error = V4ConfigError;

    async fn apply(&mut self, configuration: &DurableConfig) -> Result<(), Self::Error> {
        self.owner.apply_configuration(configuration).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use heapless::Vec;
    use radio_hand::control::{
        ManagementCarrierSet, PublicConfigurationV1, ReticulumTransportPolicy,
    };

    fn config(relay: bool, carriers: u8, sealed: bool) -> DurableConfig {
        let transport =
            ReticulumTransportPolicy::new(relay, false, if relay { 1 } else { 0 }).unwrap();
        let public = PublicConfigurationV1::new(
            Region::Us915,
            selvage::PhyProfile::meshtastic_long_fast(906_875_000),
            transport,
            ManagementCarrierSet::from_mask(carriers).unwrap(),
        )
        .unwrap();
        let mut sealed_credentials = Vec::new();
        if sealed {
            sealed_credentials.push(1).unwrap();
        }
        DurableConfig {
            public,
            sealed_credentials,
        }
    }

    #[test]
    fn preflight_refuses_a_pending_frame_before_an_rx_rearm() {
        assert_eq!(
            classify_quiet_preflight(false, true, true),
            V4QuietPreflight::CompletedFramePending
        );
        assert_eq!(
            classify_quiet_preflight(false, false, true),
            V4QuietPreflight::ReceiveSetupOwed
        );
        assert_eq!(
            classify_quiet_preflight(false, false, false),
            V4QuietPreflight::Ready
        );
        assert_eq!(
            classify_quiet_preflight(true, false, false),
            V4QuietPreflight::RadioWaitArmed
        );
    }

    #[test]
    fn direct_image_capability_check_is_fail_closed() {
        assert_eq!(
            first_write_configuration_feasible(&config(false, LOCAL_WIRED_USB_MASK, false)),
            Ok(())
        );
        assert_eq!(
            first_write_configuration_feasible(&config(true, LOCAL_WIRED_USB_MASK, false)),
            if cfg!(feature = "node") {
                Ok(())
            } else {
                Err(V4ConfigError::ResidentReticulumRelayUnsupported)
            }
        );
        assert_eq!(
            first_write_configuration_feasible(&config(false, LOCAL_WIRED_USB_MASK | 2, false)),
            Err(V4ConfigError::UnsupportedManagementCarriers {
                requested_mask: LOCAL_WIRED_USB_MASK | 2
            })
        );
        assert_eq!(
            first_write_configuration_feasible(&config(false, LOCAL_WIRED_USB_MASK, true)),
            Err(V4ConfigError::SealedCredentialsUnsupported)
        );
    }

    #[test]
    fn reset_latch_only_clears_after_completion() {
        let mut latch = ResetLatch::armed();
        assert!(latch.needs_reset());
        latch.complete();
        assert!(!latch.needs_reset());
    }

    #[test]
    fn radio_fault_and_unknown_profile_results_require_reset() {
        assert_eq!(
            classify_profile_apply_result(selvage::CONFIG_RADIO_FAULT),
            V4ProfileApplyResult::ResetRequired
        );
        assert_eq!(
            classify_profile_apply_result(0xff),
            V4ProfileApplyResult::ResetRequired
        );
        assert_ne!(
            classify_profile_apply_result(selvage::CONFIG_RADIO_FAULT),
            V4ProfileApplyResult::SafeRefusal
        );
    }
}
