use core::time::Duration;

use crate::lora::LoRaParams;

#[derive(Debug, Clone)]
pub enum ModemEvent {
    Received {
        frame: Vec<u8>,
        rssi_dbm: i16,
        snr_db: f32,
    },
    TxDone { airtime: Duration },
    ChannelBusy,
    ChannelClear,
}

#[derive(Debug)]
pub enum ModemError {
    Busy,
    TooLong { max: usize },
    Unsupported,
    Transport(Box<dyn core::error::Error + Send + Sync>),
}

impl core::fmt::Display for ModemError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            ModemError::Busy => write!(f, "modem busy"),
            ModemError::TooLong { max } => write!(f, "frame exceeds max length {max}"),
            ModemError::Unsupported => write!(f, "unsupported parameters"),
            ModemError::Transport(e) => write!(f, "transport error: {e}"),
        }
    }
}

impl core::error::Error for ModemError {}

pub trait Modem {
    fn params(&self) -> LoRaParams;

    fn set_params(&mut self, params: LoRaParams) -> Result<(), ModemError>;

    fn max_frame_len(&self) -> usize;

    fn enqueue(&mut self, frame: &[u8]) -> Result<Duration, ModemError>;

    fn poll(&mut self) -> Option<ModemEvent>;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lora::CodingRate;
    use std::collections::VecDeque;

    struct Loopback {
        params: LoRaParams,
        events: VecDeque<ModemEvent>,
    }

    impl Loopback {
        fn new() -> Self {
            Loopback {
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

    impl Modem for Loopback {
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
            if frame.len() > self.max_frame_len() {
                return Err(ModemError::TooLong {
                    max: self.max_frame_len(),
                });
            }
            let airtime = self.params.time_on_air(frame.len());
            self.events.push_back(ModemEvent::TxDone { airtime });
            self.events.push_back(ModemEvent::Received {
                frame: frame.to_vec(),
                rssi_dbm: -80,
                snr_db: 9.0,
            });
            Ok(airtime)
        }
        fn poll(&mut self) -> Option<ModemEvent> {
            self.events.pop_front()
        }
    }

    #[test]
    fn drives_as_a_trait_object() {
        let mut modem: Box<dyn Modem> = Box::new(Loopback::new());
        let airtime = modem.enqueue(b"hello over the air").unwrap();
        assert_eq!(airtime, modem.params().time_on_air(18));

        assert!(matches!(modem.poll(), Some(ModemEvent::TxDone { .. })));
        match modem.poll() {
            Some(ModemEvent::Received { frame, .. }) => {
                assert_eq!(frame, b"hello over the air");
            }
            other => panic!("expected a received frame, got {other:?}"),
        }
        assert!(modem.poll().is_none());
    }

    #[test]
    fn rejects_an_oversize_frame() {
        let mut modem = Loopback::new();
        let big = vec![0u8; 256];
        assert!(matches!(
            modem.enqueue(&big),
            Err(ModemError::TooLong { max: 255 })
        ));
    }
}
