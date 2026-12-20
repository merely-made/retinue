use lora_phy::mod_params::{ModulationParams, PacketParams};
use lora_phy::mod_traits::RadioKind;
use lora_phy::{DelayNs, LoRa};
use selvage::{
    CONFIG_ACCEPTED, CONFIG_MALFORMED, CONFIG_RADIO_FAULT, CONFIG_UNSUPPORTED, PhyProfile,
};

use crate::phy::{bandwidth, coding_rate, spreading_factor};

pub struct Applied {
    pub modulation: ModulationParams,
    pub tx: PacketParams,
    pub rx: PacketParams,
    pub tx_power_dbm: i32,
}

const MAX_RX_PAYLOAD: u8 = 255;

pub async fn apply_profile<RK, DLY>(
    lora: &mut LoRa<RK, DLY>,
    profile: &PhyProfile,
) -> Result<Applied, u8>
where
    RK: RadioKind,
    DLY: DelayNs,
{
    let Some(((sf, bw), cr)) = spreading_factor(profile.spreading_factor)
        .zip(bandwidth(profile.bandwidth_hz))
        .zip(coding_rate(profile.coding_rate_denominator))
    else {
        return Err(CONFIG_UNSUPPORTED);
    };

    let modulation = lora
        .create_modulation_params(sf, bw, cr, profile.frequency_hz)
        .map_err(|_| CONFIG_UNSUPPORTED)?;

    let implicit_header = !profile.explicit_header;
    let tx = lora
        .create_tx_packet_params(
            profile.preamble_symbols,
            implicit_header,
            profile.crc,
            profile.invert_iq,
            &modulation,
        )
        .map_err(|_| CONFIG_UNSUPPORTED)?;
    let rx = lora
        .create_rx_packet_params(
            profile.preamble_symbols,
            implicit_header,
            MAX_RX_PAYLOAD,
            profile.crc,
            profile.invert_iq,
            &modulation,
        )
        .map_err(|_| CONFIG_UNSUPPORTED)?;

    lora.set_sync_word(profile.sync_word)
        .await
        .map_err(|_| CONFIG_RADIO_FAULT)?;

    Ok(Applied {
        modulation,
        tx,
        rx,
        tx_power_dbm: i32::from(profile.tx_power_dbm),
    })
}

pub const MALFORMED: u8 = CONFIG_MALFORMED;

pub const ACCEPTED: u8 = CONFIG_ACCEPTED;
