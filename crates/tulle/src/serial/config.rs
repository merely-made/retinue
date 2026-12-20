use std::time::Duration;

#[derive(Clone, Debug)]
pub struct SerialPumpConfig {
    pub baud_rate: u32,
    pub open_settle: Duration,
    pub init_retry: Duration,
    pub turnaround: Duration,
    pub busy_retry: Duration,
    pub tx_queue: usize,
    pub rx_queue: usize,
    pub idle_reset: Duration,
    pub flow_unlock: Duration,
    pub reconnect: Duration,
    pub keepalive: Option<Duration>,
    pub detect_timeout: Option<Duration>,
}

impl SerialPumpConfig {
    pub fn tcp() -> Self {
        Self {
            open_settle: Duration::from_secs(2),
            idle_reset: Duration::from_millis(1_500),
            keepalive: Some(Duration::from_millis(3_500)),
            detect_timeout: Some(Duration::from_secs(5)),
            ..Self::default()
        }
    }
}

impl Default for SerialPumpConfig {
    fn default() -> Self {
        Self {
            baud_rate: 115_200,
            open_settle: Duration::from_secs(3),
            init_retry: Duration::from_secs(6),
            turnaround: Duration::from_millis(180),
            busy_retry: Duration::from_millis(50),
            tx_queue: 32,
            rx_queue: 32,
            idle_reset: Duration::from_millis(100),
            flow_unlock: Duration::from_secs(5),
            reconnect: Duration::from_secs(5),
            keepalive: None,
            detect_timeout: None,
        }
    }
}

pub const RNODE_TCP_PORT: u16 = 7633;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RNodePort {
    Serial(String),
    Tcp { host: String, port: u16 },
}

impl RNodePort {
    pub fn parse(value: &str) -> Option<Self> {
        let scheme = |name: &str| {
            value
                .get(..name.len())
                .is_some_and(|head| head.eq_ignore_ascii_case(name))
        };
        if scheme("ble://") {
            return None;
        }
        if scheme("tcp://") {
            let host = &value["tcp://".len()..];
            return (!host.is_empty()).then(|| Self::Tcp {
                host: host.to_string(),
                port: RNODE_TCP_PORT,
            });
        }
        Some(Self::Serial(value.to_string()))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PumpStatus {
    Settling,
    Initializing,
    Online { firmware: Option<(u8, u8)> },
    Fault(String),
    Stopped,
}
