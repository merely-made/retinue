use core::time::Duration;
use selvage::PhyProfile;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CodingRate {
    Cr45,
    Cr46,
    Cr47,
    Cr48,
}

impl CodingRate {
    fn value(self) -> i64 {
        match self {
            CodingRate::Cr45 => 1,
            CodingRate::Cr46 => 2,
            CodingRate::Cr47 => 3,
            CodingRate::Cr48 => 4,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PhyChip {
    #[default]
    Sx127x,
    Sx126x,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LoRaParams {
    pub spreading_factor: u8,
    pub bandwidth_hz: u32,
    pub coding_rate: CodingRate,
    pub frequency_hz: u32,
    pub tx_power_dbm: u8,
    pub preamble_syms: u16,
    pub explicit_header: bool,
    pub crc: bool,
}

impl LoRaParams {
    pub fn symbol_time(&self) -> Duration {
        Duration::from_secs_f64((1u64 << self.spreading_factor) as f64 / self.bandwidth_hz as f64)
    }

    pub fn low_data_rate_optimize(&self) -> bool {
        self.symbol_time() > Duration::from_micros(16_000)
    }

    pub fn payload_symbols(&self, payload_len: usize) -> u32 {
        self.payload_symbols_on(PhyChip::Sx127x, payload_len)
    }

    fn short_sf(&self, chip: PhyChip) -> bool {
        chip == PhyChip::Sx126x && self.spreading_factor < 7
    }

    pub fn payload_symbols_on(&self, chip: PhyChip, payload_len: usize) -> u32 {
        let sf = self.spreading_factor as i64;
        let pl = payload_len as i64;
        let crc = if self.crc { 1 } else { 0 };
        let ih = if self.explicit_header { 0 } else { 1 };
        let short = self.short_sf(chip);
        let de = if !short && self.low_data_rate_optimize() {
            1
        } else {
            0
        };

        let header_bits = if short { 20 } else { 28 };
        let num = 8 * pl - 4 * sf + header_bits + 16 * crc - 20 * ih;
        let den = 4 * (sf - 2 * de);
        let ceil = if num > 0 {
            (num + den - 1) / den
        } else {
            num / den
        };
        let term = (ceil * (self.coding_rate.value() + 4)).max(0);
        (8 + term) as u32
    }

    pub fn time_on_air(&self, payload_len: usize) -> Duration {
        self.time_on_air_on(PhyChip::Sx127x, payload_len)
    }

    pub fn time_on_air_on(&self, chip: PhyChip, payload_len: usize) -> Duration {
        let t_sym = (1u64 << self.spreading_factor) as f64 / self.bandwidth_hz as f64;
        let sync = if self.short_sf(chip) { 6.25 } else { 4.25 };
        let t_preamble = (self.preamble_syms as f64 + sync) * t_sym;
        let t_payload = self.payload_symbols_on(chip, payload_len) as f64 * t_sym;
        Duration::from_secs_f64(t_preamble + t_payload)
    }

    pub fn time_on_air_ms(&self, payload_len: usize) -> u64 {
        self.time_on_air(payload_len)
            .as_secs_f64()
            .mul_add(1000.0, 0.5) as u64
    }
}

impl TryFrom<PhyProfile> for LoRaParams {
    type Error = &'static str;

    fn try_from(profile: PhyProfile) -> Result<Self, Self::Error> {
        let coding_rate = match profile.coding_rate_denominator {
            5 => CodingRate::Cr45,
            6 => CodingRate::Cr46,
            7 => CodingRate::Cr47,
            8 => CodingRate::Cr48,
            _ => return Err("unsupported LoRa coding rate"),
        };
        let tx_power_dbm = u8::try_from(profile.tx_power_dbm)
            .map_err(|_| "negative transmit power is unsupported by the airtime settings")?;
        Ok(Self {
            spreading_factor: profile.spreading_factor,
            bandwidth_hz: profile.bandwidth_hz,
            coding_rate,
            frequency_hz: profile.frequency_hz,
            tx_power_dbm,
            preamble_syms: profile.preamble_symbols,
            explicit_header: profile.explicit_header,
            crc: profile.crc,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn params(sf: u8, bw: u32) -> LoRaParams {
        LoRaParams {
            spreading_factor: sf,
            bandwidth_hz: bw,
            coding_rate: CodingRate::Cr45,
            frequency_hz: 915_000_000,
            tx_power_dbm: 7,
            preamble_syms: 8,
            explicit_header: true,
            crc: true,
        }
    }

    #[test]
    fn time_on_air_matches_semtech_reference_vectors() {
        let vectors: &[(u8, u32, usize, f64)] = &[
            (7, 125_000, 12, 41.216),
            (7, 125_000, 20, 56.576),
            (7, 125_000, 64, 118.016),
            (9, 125_000, 20, 185.344),
            (10, 125_000, 20, 370.688),
            (11, 125_000, 20, 741.376),
            (12, 125_000, 12, 1155.072),
            (12, 125_000, 20, 1318.912),
            (12, 125_000, 51, 2465.792),
            (7, 250_000, 20, 28.288),
            (7, 500_000, 20, 14.144),
            (12, 500_000, 20, 329.728),
        ];
        for &(sf, bw, pl, expected_ms) in vectors {
            let got = params(sf, bw).time_on_air(pl).as_secs_f64() * 1000.0;
            assert!(
                (got - expected_ms).abs() < 0.01,
                "SF{sf} BW{bw} PL{pl}: got {got:.3} ms, expected {expected_ms:.3} ms",
            );
        }
    }

    #[test]
    fn sx126x_short_spreading_factors_follow_the_datasheet() {
        let mut p = params(5, 125_000);
        let ms = |p: &LoRaParams, chip, pl| p.time_on_air_on(chip, pl).as_secs_f64() * 1e3;
        assert!((ms(&p, PhyChip::Sx126x, 20) - 17.216).abs() < 1e-6);
        p = LoRaParams {
            coding_rate: CodingRate::Cr48,
            ..params(6, 500_000)
        };
        assert!((ms(&p, PhyChip::Sx126x, 64) - 25.376).abs() < 1e-6);
        p = LoRaParams {
            explicit_header: false,
            crc: false,
            ..params(6, 125_000)
        };
        assert_eq!(p.payload_symbols_on(PhyChip::Sx126x, 1), 8);
        assert!((ms(&p, PhyChip::Sx126x, 1) - 11.392).abs() < 1e-6);
        assert_ne!(p.time_on_air(1), p.time_on_air_on(PhyChip::Sx126x, 1));
        for sf in 7..=12 {
            let p = params(sf, 125_000);
            assert_eq!(p.time_on_air(51), p.time_on_air_on(PhyChip::Sx126x, 51));
        }
    }

    #[test]
    fn low_data_rate_optimize_threshold() {
        assert!(!params(10, 125_000).low_data_rate_optimize());
        assert!(params(11, 125_000).low_data_rate_optimize());
        assert!(params(12, 125_000).low_data_rate_optimize());
        assert!(!params(11, 250_000).low_data_rate_optimize());
        assert!(params(12, 250_000).low_data_rate_optimize());
        assert!(!params(12, 500_000).low_data_rate_optimize());
    }

    #[test]
    fn symbol_time_is_two_pow_sf_over_bw() {
        assert!((params(7, 125_000).symbol_time().as_secs_f64() - 0.001_024).abs() < 1e-9);
    }

    #[test]
    fn time_on_air_ms_rounds() {
        assert_eq!(params(7, 125_000).time_on_air_ms(64), 118);
    }
}
