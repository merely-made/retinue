use embassy_time::{Duration, Instant, with_timeout};
use lora_phy::DelayNs;
use lora_phy::mod_traits::RadioKind;
use radio_face::LedSignal;
use selvage::PhyProfile;

use super::{CadObservation, CaptureArm, Executive, RadioFault};
use crate::observation::owner::{
    CONTINUITY_CAD, CONTINUITY_RETUNE, CONTINUITY_TRANSMIT, OwnerObservations,
};
use crate::observation::{RefusalReason, RequestKind};
use crate::service;

const TX_DEADLINE: Duration = Duration::from_secs(3);

const DUTY_WINDOW_MS: u64 = 3_600_000;

const CAD_ATTEMPTS: u8 = 8;

const CAD_BACKOFF_FLOOR_MS: u64 = 20;

impl<'r, RK: RadioKind, DLY: DelayNs> Executive<'r, RK, DLY> {
    pub async fn transmit(&mut self, frame: &[u8]) -> u8 {
        let work = self
            .observations
            .as_deref_mut()
            .and_then(OwnerObservations::next_work);
        let Some(profile) = self.region.profile() else {
            self.diag.tx_no_region = self.diag.tx_no_region.saturating_add(1);
            self.refuse_observation(RequestKind::Transmit, RefusalReason::MissingRegion, work);
            return selvage::TX_NO_REGION;
        };

        if profile.duty_permille > 0 {
            let now = Instant::now();
            match self.duty_window_start {
                Some(start) if now.duration_since(start).as_millis() < DUTY_WINDOW_MS => {}
                _ => {
                    self.duty_window_start = Some(now);
                    self.duty_spent_ms = 0;
                }
            }
            let budget_ms = DUTY_WINDOW_MS / 1_000 * u64::from(profile.duty_permille);
            if self.duty_spent_ms >= budget_ms {
                self.diag.tx_over_duty = self.diag.tx_over_duty.saturating_add(1);
                self.refuse_observation(RequestKind::Transmit, RefusalReason::DutyBudget, work);
                return selvage::TX_OVER_DUTY;
            }
        }

        if self.listen_first && !self.listen_before_talk().await {
            if profile.listen_required {
                self.diag.tx_channel_busy = self.diag.tx_channel_busy.saturating_add(1);
                self.radio.prepare_rx = true;
                self.refuse_observation(RequestKind::Transmit, RefusalReason::ChannelBusy, work);
                return selvage::TX_CHANNEL_BUSY;
            }
            self.diag.cad_override = self.diag.cad_override.saturating_add(1);
        }

        let prepared = {
            let observations = &mut self.observations;
            self.lora
                .prepare_for_tx_with_stopped(
                    &self.radio.modulation,
                    &mut self.radio.tx,
                    self.radio.tx_power_dbm,
                    frame,
                    || {
                        if let Some(observations) = observations.as_deref_mut() {
                            observations.listening_stopped(Self::observation_uptime_ms(), 0);
                        }
                    },
                )
                .await
                .is_ok()
        };
        self.radio.prepare_rx = true;
        if !prepared {
            self.invalidate_observation(CONTINUITY_TRANSMIT);
            self.refuse_observation(RequestKind::Transmit, RefusalReason::RadioFault, work);
            return selvage::TX_RADIO_FAULT;
        }
        let tx_started = Instant::now();
        let profile = self.radio.profile;
        let observations = &mut self.observations;
        let code = match with_timeout(
            TX_DEADLINE,
            self.lora.tx_with_started(|| {
                if let (Some(observations), Some(work)) = (observations.as_deref_mut(), work) {
                    observations.tx_started(
                        Self::observation_uptime_ms(),
                        profile,
                        frame.len(),
                        work,
                    );
                }
            }),
        )
        .await
        {
            Ok(Ok(())) => selvage::TX_ACCEPTED,
            Ok(Err(_)) => selvage::TX_RADIO_FAULT,
            Err(_) => selvage::TX_TIMEOUT,
        };
        self.duty_spent_ms = self
            .duty_spent_ms
            .saturating_add(tx_started.elapsed().as_millis());
        if code == selvage::TX_ACCEPTED {
            self.diag.tx_ok = self.diag.tx_ok.saturating_add(1);
            if let (Some(observations), Some(work)) = (self.observations.as_deref_mut(), work) {
                observations.tx_finished(Self::observation_uptime_ms(), work);
            }
        } else {
            self.diag.tx_err = self.diag.tx_err.saturating_add(1);
            self.invalidate_observation(CONTINUITY_TRANSMIT);
        }
        code
    }

    async fn listen_before_talk(&mut self) -> bool {
        for attempt in 0..CAD_ATTEMPTS {
            self.invalidate_observation(CONTINUITY_CAD);
            if self
                .lora
                .prepare_for_cad(&self.radio.modulation)
                .await
                .is_err()
            {
                self.diag.cad_fault = self.diag.cad_fault.saturating_add(1);
                return true;
            }
            match self.lora.cad(&self.radio.modulation).await {
                Ok(false) => {
                    self.diag.cad_clear = self.diag.cad_clear.saturating_add(1);
                    return true;
                }
                Ok(true) => {
                    self.diag.cad_busy = self.diag.cad_busy.saturating_add(1);
                }
                Err(_) => {
                    self.diag.cad_fault = self.diag.cad_fault.saturating_add(1);
                    return true;
                }
            }
            embassy_time::Timer::after_millis(self.backoff_ms(attempt)).await;
        }
        false
    }

    fn backoff_ms(&mut self, attempt: u8) -> u64 {
        let mut byte = [0_u8; 1];
        let jitter = match self.store.random(&mut byte) {
            Ok(()) => u64::from(byte[0]),
            Err(_) => 0,
        };
        let width = CAD_BACKOFF_FLOOR_MS << u32::from(attempt.min(3));
        CAD_BACKOFF_FLOOR_MS + (jitter * width / 256)
    }

    pub async fn apply_profile(&mut self, profile: &PhyProfile) -> u8 {
        let work = self
            .observations
            .as_deref_mut()
            .and_then(OwnerObservations::next_work);
        let Some(region) = self.region.profile() else {
            self.refuse_observation(RequestKind::Retune, RefusalReason::MissingRegion, work);
            return selvage::CONFIG_OUT_OF_REGION;
        };
        if !region.allows_frequency(profile.frequency_hz) {
            self.refuse_observation(RequestKind::Retune, RefusalReason::InvalidProfile, work);
            return selvage::CONFIG_OUT_OF_REGION;
        }
        let front_end = self.radio.front_end;
        let mut clamped = *profile;
        let plan =
            front_end.plan(region.clamp_power(profile.tx_power_dbm, front_end.max_antenna_dbm()));
        clamped.tx_power_dbm = plan.antenna_dbm;
        let mut chip = clamped;
        chip.tx_power_dbm = plan.chip_dbm;
        let previous_pa = front_end.plan(self.radio.profile.tx_power_dbm).pa;
        self.invalidate_observation(CONTINUITY_RETUNE);

        front_end.select(false);
        match service::apply_profile(self.lora, &chip).await {
            Ok(applied) => {
                front_end.select(plan.pa);
                self.radio.modulation = applied.modulation;
                self.radio.tx = applied.tx;
                self.radio.rx = applied.rx;
                self.radio.tx_power_dbm = applied.tx_power_dbm;
                self.radio.profile = clamped;
                self.radio.prepare_rx = true;
                crate::board_status::apply_profile(self.status, clamped);
                self.publish(LedSignal::Idle);
                service::ACCEPTED
            }
            Err(code) => {
                front_end.select(previous_pa);
                let reason = if code == selvage::CONFIG_RADIO_FAULT {
                    RefusalReason::RadioFault
                } else {
                    RefusalReason::InvalidProfile
                };
                self.refuse_observation(RequestKind::Retune, reason, work);
                code
            }
        }
    }

    pub async fn observe_cad(
        &mut self,
        profile: &PhyProfile,
    ) -> Result<CadObservation, RadioFault> {
        let apply_started = Instant::now();
        if self.apply_profile(profile).await != service::ACCEPTED {
            return Err(RadioFault);
        }
        let apply_us = apply_started.elapsed().as_micros();

        let retune_started = Instant::now();
        self.lora
            .prepare_for_cad(&self.radio.modulation)
            .await
            .map_err(|_| RadioFault)?;
        let retune_us = retune_started.elapsed().as_micros();

        let cad_started = Instant::now();
        let activity = self
            .lora
            .cad(&self.radio.modulation)
            .await
            .map_err(|_| RadioFault)?;
        let cad_us = cad_started.elapsed().as_micros();
        self.radio.prepare_rx = true;
        Ok(CadObservation {
            apply_us,
            retune_us,
            cad_us,
            activity,
        })
    }

    pub async fn arm_capture(&mut self, profile: &PhyProfile) -> Result<CaptureArm, RadioFault> {
        let apply_started = Instant::now();
        if self.apply_profile(profile).await != service::ACCEPTED {
            return Err(RadioFault);
        }
        let apply_us = apply_started.elapsed().as_micros();

        let handoff_started = Instant::now();
        self.ensure_rx().await?;
        let handoff_us = handoff_started.elapsed().as_micros();
        Ok(CaptureArm {
            apply_us,
            handoff_us,
        })
    }
}
