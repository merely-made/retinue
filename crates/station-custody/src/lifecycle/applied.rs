use std::fmt;
use std::future::Future;

use postilion::control::verified::{UsbControlError, UsbControlTransport};
use radio_hand::applied::{AppliedRadio, Relay};
use radio_hand::control::PublicConfigurationV1;
use serde::Serialize;
use tokio::io::{AsyncRead, AsyncWrite};

const PROBE: &[u8] = b"applied\n";
const PREFIX: &str = "applied ";

pub trait AppliedLineSource {
    type LineError: fmt::Display;

    fn applied_line(&mut self) -> impl Future<Output = Result<String, Self::LineError>>;
}

impl<T> AppliedLineSource for UsbControlTransport<T>
where
    T: AsyncRead + AsyncWrite + Unpin,
{
    type LineError = UsbControlError;

    async fn applied_line(&mut self) -> Result<String, UsbControlError> {
        self.diagnostic_line(PROBE, PREFIX).await
    }
}

#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
pub struct AppliedRecord {
    pub region: String,
    pub frequency_hz: u32,
    pub bandwidth_hz: u32,
    pub spreading_factor: u8,
    pub coding_rate_denominator: u8,
    pub preamble_symbols: u16,
    pub sync_word: String,
    pub sync_register: String,
    pub tx_power_dbm: i8,
    pub relay: &'static str,
    pub relay_announces: Option<bool>,
    pub relay_packets: Option<bool>,
}

impl AppliedRecord {
    pub fn of(applied: &AppliedRadio) -> Self {
        let (relay, relay_announces, relay_packets) = match applied.relay {
            Relay::NotServed => ("not-served", None, None),
            Relay::Unclaimed => ("unclaimed", None, None),
            Relay::Claimed { announces, packets } => ("claimed", Some(announces), Some(packets)),
        };
        Self {
            region: applied.region.name().to_string(),
            frequency_hz: applied.frequency_hz,
            bandwidth_hz: applied.bandwidth_hz,
            spreading_factor: applied.spreading_factor,
            coding_rate_denominator: applied.coding_rate_denominator,
            preamble_symbols: applied.preamble_symbols,
            sync_word: format!("0x{:02x}", applied.sync_word),
            sync_register: format!("0x{:04x}", applied.sync_register()),
            tx_power_dbm: applied.tx_power_dbm,
            relay,
            relay_announces,
            relay_packets,
        }
    }
}

pub fn matches_candidate(applied: &AppliedRadio, candidate: &PublicConfigurationV1) -> bool {
    let phy = candidate.requested_reticulum_phy();
    let transport = candidate.reticulum_transport();
    let relay = match applied.relay {
        Relay::NotServed => true,
        Relay::Unclaimed => false,
        Relay::Claimed { announces, packets } => {
            announces == transport.relay_announces && packets == transport.relay_packets
        }
    };
    relay
        && applied.region == candidate.region()
        && applied.frequency_hz == phy.frequency_hz
        && applied.bandwidth_hz == phy.bandwidth_hz
        && applied.spreading_factor == phy.spreading_factor
        && applied.coding_rate_denominator == phy.coding_rate_denominator
        && applied.preamble_symbols == phy.preamble_symbols
        && applied.sync_word == phy.sync_word
}
