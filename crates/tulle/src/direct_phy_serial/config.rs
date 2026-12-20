use std::time::Duration;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WakeSequence {
    pub preamble: Vec<u8>,
    pub settle: Duration,
}

impl Default for WakeSequence {
    fn default() -> Self {
        Self {
            preamble: vec![crate::WAKE_BYTE; 8],
            settle: Duration::from_millis(10),
        }
    }
}

#[derive(Clone, Debug)]
pub struct DirectPhySerialConfig {
    pub baud_rate: u32,
    pub dtr: bool,
    pub rts: bool,
    pub open_settle: Duration,
    pub online_timeout: Duration,
    pub transmit_timeout: Duration,
    pub tx_queue: usize,
    pub rx_queue: usize,
    pub wake: Option<WakeSequence>,
}

impl Default for DirectPhySerialConfig {
    fn default() -> Self {
        Self {
            baud_rate: 115_200,
            dtr: true,
            rts: false,
            open_settle: Duration::from_millis(800),
            online_timeout: Duration::from_secs(3),
            transmit_timeout: Duration::from_secs(5),
            tx_queue: 32,
            rx_queue: 32,
            wake: None,
        }
    }
}

impl DirectPhySerialConfig {
    pub fn low_power_uart() -> Self {
        Self {
            wake: Some(WakeSequence::default()),
            ..Self::default()
        }
    }
}
