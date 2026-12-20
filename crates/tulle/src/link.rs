use core::time::Duration;

use crate::airtime::AirtimeBudget;
use crate::modem::{Modem, ModemError, ModemEvent};

#[derive(Debug, Clone, PartialEq)]
pub struct Received {
    pub frame: Vec<u8>,
    pub rssi_dbm: i16,
    pub snr_db: f32,
}

#[derive(Debug)]
pub enum SendOutcome {
    Sent { airtime: Duration },
    DutyCycleBlocked { retry_at_ms: Option<u64> },
    AnnouncePaced { retry_at_ms: Option<u64> },
    Failed(ModemError),
}

pub struct RadioLink<M> {
    modem: M,
    budget: AirtimeBudget,
}

impl<M: Modem> RadioLink<M> {
    pub fn new(modem: M, budget: AirtimeBudget) -> Self {
        RadioLink { modem, budget }
    }

    pub fn modem(&self) -> &M {
        &self.modem
    }

    pub fn modem_mut(&mut self) -> &mut M {
        &mut self.modem
    }

    pub fn send(&mut self, frame: &[u8], now_ms: u64) -> SendOutcome {
        self.send_inner(frame, now_ms, false)
    }

    pub fn send_announcement(&mut self, frame: &[u8], now_ms: u64) -> SendOutcome {
        self.send_inner(frame, now_ms, true)
    }

    fn send_inner(&mut self, frame: &[u8], now_ms: u64, announce: bool) -> SendOutcome {
        let airtime_ms = self.modem.params().time_on_air_ms(frame.len());
        if !self.budget.may_transmit(now_ms, airtime_ms) {
            return SendOutcome::DutyCycleBlocked {
                retry_at_ms: self.budget.next_slot(now_ms, airtime_ms),
            };
        }
        if announce && !self.budget.may_transmit_announce(now_ms, airtime_ms) {
            return SendOutcome::AnnouncePaced {
                retry_at_ms: self.budget.next_announce_slot(now_ms, airtime_ms),
            };
        }
        match self.modem.enqueue(frame) {
            Ok(airtime) => {
                if announce {
                    self.budget.record_announce(now_ms, airtime_ms);
                } else {
                    self.budget.record(now_ms, airtime_ms);
                }
                SendOutcome::Sent { airtime }
            }
            Err(e) => SendOutcome::Failed(e),
        }
    }

    pub fn recv(&mut self) -> Option<Received> {
        while let Some(event) = self.modem.poll() {
            if let ModemEvent::Received {
                frame,
                rssi_dbm,
                snr_db,
            } = event
            {
                return Some(Received {
                    frame,
                    rssi_dbm,
                    snr_db,
                });
            }
        }
        None
    }

    pub fn airtime_spent_ms(&mut self, now_ms: u64) -> u64 {
        self.budget.spent_ms(now_ms)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lora::{CodingRate, LoRaParams};
    use std::collections::VecDeque;

    struct Echo {
        params: LoRaParams,
        events: VecDeque<ModemEvent>,
    }

    impl Echo {
        fn new() -> Self {
            Echo {
                params: LoRaParams {
                    spreading_factor: 7,
                    bandwidth_hz: 125_000,
                    coding_rate: CodingRate::Cr45,
                    frequency_hz: 915_000_000,
                    tx_power_dbm: 7,
                    preamble_syms: 8,
                    explicit_header: true,
                    crc: true,
                },
                events: VecDeque::new(),
            }
        }
    }

    impl Modem for Echo {
        fn params(&self) -> LoRaParams {
            self.params
        }
        fn set_params(&mut self, params: LoRaParams) -> Result<(), ModemError> {
            self.params = params;
            Ok(())
        }
        fn max_frame_len(&self) -> usize {
            255
        }
        fn enqueue(&mut self, frame: &[u8]) -> Result<Duration, ModemError> {
            let airtime = self.params.time_on_air(frame.len());
            self.events.push_back(ModemEvent::Received {
                frame: frame.to_vec(),
                rssi_dbm: -50,
                snr_db: 10.0,
            });
            Ok(airtime)
        }
        fn poll(&mut self) -> Option<ModemEvent> {
            self.events.pop_front()
        }
    }

    fn tight_link() -> RadioLink<Echo> {
        RadioLink::new(Echo::new(), AirtimeBudget::new(1000, 100))
    }

    #[test]
    fn a_send_within_budget_goes_out_and_is_received() {
        let mut link = tight_link();
        match link.send(b"hello", 0) {
            SendOutcome::Sent { .. } => {}
            other => panic!("expected Sent, got {other:?}"),
        }
        let got = link.recv().expect("the echo frame");
        assert_eq!(got.frame, b"hello");
        assert_eq!(got.rssi_dbm, -50);
    }

    #[test]
    fn the_duty_cycle_gate_blocks_and_reports_a_retry_time() {
        let mut link = tight_link();
        let payload = vec![0xAB; 12];
        assert!(matches!(link.send(&payload, 0), SendOutcome::Sent { .. }));
        assert!(matches!(link.send(&payload, 0), SendOutcome::Sent { .. }));
        match link.send(&payload, 0) {
            SendOutcome::DutyCycleBlocked {
                retry_at_ms: Some(t),
            } => {
                assert!(t > 0, "a future retry time");
                assert!(matches!(link.send(&payload, t), SendOutcome::Sent { .. }));
            }
            other => panic!("expected DutyCycleBlocked, got {other:?}"),
        }
    }

    #[test]
    fn budget_recovers_after_the_window_passes() {
        let mut link = tight_link();
        let payload = vec![0u8; 30];
        assert!(matches!(link.send(&payload, 0), SendOutcome::Sent { .. }));
        assert!(matches!(
            link.send(&payload, 10),
            SendOutcome::DutyCycleBlocked { .. }
        ));
        assert!(matches!(
            link.send(&payload, 1200),
            SendOutcome::Sent { .. }
        ));
    }

    #[test]
    fn a_frame_larger_than_the_whole_allowance_can_never_fit() {
        let mut modem = Echo::new();
        modem.params.spreading_factor = 12;
        let mut link = RadioLink::new(modem, AirtimeBudget::new(1000, 1));
        match link.send(b"anything", 0) {
            SendOutcome::DutyCycleBlocked { retry_at_ms: None } => {}
            other => panic!("expected never-fits, got {other:?}"),
        }
    }

    #[test]
    fn announce_pacing_uses_the_same_shared_airtime_budget() {
        let mut link = RadioLink::new(
            Echo::new(),
            AirtimeBudget::new(1_000, 1_000).with_announce_pacing(
                crate::airtime::AnnouncePacing::Limited { cap_per_mille: 500 },
            ),
        );
        let frame = vec![0xAA; 12];
        assert!(matches!(
            link.send_announcement(&frame, 0),
            SendOutcome::Sent { .. }
        ));
        match link.send_announcement(&frame, 1) {
            SendOutcome::AnnouncePaced {
                retry_at_ms: Some(retry),
            } => assert!(retry > 1),
            other => panic!("expected announcement pacing, got {other:?}"),
        }
        assert!(matches!(link.send(b"data", 1), SendOutcome::Sent { .. }));
    }
}
