use lora_modulation::{Bandwidth, CodingRate, SpreadingFactor};

pub fn spreading_factor(value: u8) -> Option<SpreadingFactor> {
    Some(match value {
        5 => SpreadingFactor::_5,
        6 => SpreadingFactor::_6,
        7 => SpreadingFactor::_7,
        8 => SpreadingFactor::_8,
        9 => SpreadingFactor::_9,
        10 => SpreadingFactor::_10,
        11 => SpreadingFactor::_11,
        12 => SpreadingFactor::_12,
        _ => return None,
    })
}

pub fn bandwidth(value: u32) -> Option<Bandwidth> {
    Some(match value {
        7_810 => Bandwidth::_7KHz,
        10_420 => Bandwidth::_10KHz,
        15_630 => Bandwidth::_15KHz,
        20_830 => Bandwidth::_20KHz,
        31_250 => Bandwidth::_31KHz,
        41_670 => Bandwidth::_41KHz,
        62_500 => Bandwidth::_62KHz,
        125_000 => Bandwidth::_125KHz,
        250_000 => Bandwidth::_250KHz,
        500_000 => Bandwidth::_500KHz,
        _ => return None,
    })
}

pub fn coding_rate(value: u8) -> Option<CodingRate> {
    Some(match value {
        5 => CodingRate::_4_5,
        6 => CodingRate::_4_6,
        7 => CodingRate::_4_7,
        8 => CodingRate::_4_8,
        _ => return None,
    })
}

pub fn nominal_bits_ms(
    spreading_factor_value: u8,
    bandwidth_hz: u32,
    coding_rate_denominator: u8,
    bits: u64,
) -> Option<u64> {
    spreading_factor(spreading_factor_value)?;
    bandwidth(bandwidth_hz)?;
    coding_rate(coding_rate_denominator)?;
    let numerator = u128::from(bits)
        * 1_000
        * (1_u128 << spreading_factor_value)
        * u128::from(coding_rate_denominator);
    let denominator = 4 * u128::from(spreading_factor_value) * u128::from(bandwidth_hz);
    u64::try_from(numerator.div_ceil(denominator)).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nominal_airtime_follows_the_bitrate() {
        assert_eq!(nominal_bits_ms(11, 250_000, 5, 4_000), Some(3_724));
        assert_eq!(nominal_bits_ms(7, 125_000, 5, 4_000), Some(732));
        assert_eq!(nominal_bits_ms(7, 500_000, 7, 15_625), Some(1_000));
        assert_eq!(nominal_bits_ms(11, 250_000, 5, 0), Some(0));
        assert_eq!(nominal_bits_ms(13, 250_000, 5, 4_000), None);
        assert_eq!(nominal_bits_ms(11, 249_999, 5, 4_000), None);
        assert_eq!(nominal_bits_ms(11, 250_000, 4, 4_000), None);
    }

    #[test]
    fn every_spreading_factor_the_chip_has_decodes_and_nothing_else_does() {
        for sf in 5..=12u8 {
            assert!(spreading_factor(sf).is_some(), "SF{sf} is a real setting");
        }
        for sf in [0, 1, 4, 13, 255] {
            assert!(spreading_factor(sf).is_none(), "SF{sf} is not");
        }
    }

    #[test]
    fn coding_rate_takes_denominators_and_refuses_the_rest() {
        for cr in 5..=8u8 {
            assert!(coding_rate(cr).is_some(), "4/{cr} is a real setting");
        }
        for cr in [0, 1, 4, 9, 255] {
            assert!(coding_rate(cr).is_none(), "4/{cr} is not");
        }
    }

    #[test]
    fn bandwidth_is_exact_not_nearest() {
        assert!(bandwidth(250_000).is_some());
        assert!(bandwidth(249_999).is_none());
        assert!(bandwidth(250_001).is_none());
        assert!(bandwidth(0).is_none());
    }

    #[test]
    fn the_longfast_profile_decodes_end_to_end() {
        assert!(spreading_factor(11).is_some());
        assert!(bandwidth(250_000).is_some());
        assert!(coding_rate(5).is_some());
    }
}
