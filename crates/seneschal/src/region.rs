#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[repr(u8)]
pub enum Region {
    #[default]
    Unset = 0,
    Us915 = 1,
    Eu868 = 2,
    Eu433 = 3,
    Anz915 = 4,
    Jp920 = 5,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RegionProfile {
    pub name: &'static str,
    pub freq_min_hz: u32,
    pub freq_max_hz: u32,
    pub max_power_dbm: i8,
    pub duty_permille: u16,
    pub listen_required: bool,
    pub default_frequency_hz: u32,
}

const TABLE: &[(Region, RegionProfile)] = &[
    (
        Region::Us915,
        RegionProfile {
            name: "US915",
            freq_min_hz: 902_000_000,
            freq_max_hz: 928_000_000,
            max_power_dbm: 30,
            duty_permille: 0,
            listen_required: false,
            default_frequency_hz: 906_875_000,
        },
    ),
    (
        Region::Eu868,
        RegionProfile {
            name: "EU868",
            freq_min_hz: 869_400_000,
            freq_max_hz: 869_650_000,
            max_power_dbm: 27,
            duty_permille: 100,
            listen_required: false,
            default_frequency_hz: 869_525_000,
        },
    ),
    (
        Region::Eu433,
        RegionProfile {
            name: "EU433",
            freq_min_hz: 433_050_000,
            freq_max_hz: 434_790_000,
            max_power_dbm: 12,
            duty_permille: 100,
            listen_required: false,
            default_frequency_hz: 433_875_000,
        },
    ),
    (
        Region::Anz915,
        RegionProfile {
            name: "ANZ915",
            freq_min_hz: 915_000_000,
            freq_max_hz: 928_000_000,
            max_power_dbm: 30,
            duty_permille: 0,
            listen_required: false,
            default_frequency_hz: 916_875_000,
        },
    ),
    (
        Region::Jp920,
        RegionProfile {
            name: "JP920",
            freq_min_hz: 920_600_000,
            freq_max_hz: 923_400_000,
            max_power_dbm: 13,
            duty_permille: 100,
            listen_required: true,
            default_frequency_hz: 921_875_000,
        },
    ),
];

impl Region {
    pub fn from_byte(byte: u8) -> Option<Self> {
        match byte {
            0 => Some(Region::Unset),
            1 => Some(Region::Us915),
            2 => Some(Region::Eu868),
            3 => Some(Region::Eu433),
            4 => Some(Region::Anz915),
            5 => Some(Region::Jp920),
            _ => None,
        }
    }

    pub fn as_byte(self) -> u8 {
        self as u8
    }

    pub fn profile(self) -> Option<&'static RegionProfile> {
        TABLE
            .iter()
            .find(|(region, _)| *region == self)
            .map(|(_, profile)| profile)
    }

    pub fn name(self) -> &'static str {
        self.profile().map(|p| p.name).unwrap_or("unset")
    }

    pub fn choices() -> impl Iterator<Item = Region> {
        TABLE.iter().map(|(region, _)| *region)
    }
}

impl RegionProfile {
    pub fn allows_frequency(&self, frequency_hz: u32) -> bool {
        (self.freq_min_hz..=self.freq_max_hz).contains(&frequency_hz)
    }

    pub fn clamp_power(&self, requested_dbm: i8, hardware_max_dbm: i8) -> i8 {
        requested_dbm.min(self.max_power_dbm).min(hardware_max_dbm)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_region_round_trips_and_has_a_profile() {
        for region in Region::choices() {
            assert_eq!(Region::from_byte(region.as_byte()), Some(region));
            let profile = region.profile().expect("every choice has a profile");
            assert!(
                profile.allows_frequency(profile.default_frequency_hz),
                "{}: the trunk default must lie inside its own band",
                profile.name
            );
            assert!(profile.freq_min_hz < profile.freq_max_hz);
        }
    }

    #[test]
    fn unset_is_zero_has_no_profile_and_does_not_name_a_place() {
        assert_eq!(Region::Unset.as_byte(), 0);
        assert_eq!(Region::from_byte(0), Some(Region::Unset));
        assert!(Region::Unset.profile().is_none());
        assert_eq!(Region::Unset.name(), "unset");
    }

    #[test]
    fn an_unknown_byte_is_refused() {
        assert_eq!(Region::from_byte(0xEE), None);
    }

    #[test]
    fn power_clamps_to_region_then_hardware() {
        let us = Region::Us915.profile().unwrap();
        assert_eq!(us.clamp_power(30, 22), 22);
        assert_eq!(us.clamp_power(17, 22), 17);

        let jp = Region::Jp920.profile().unwrap();
        assert_eq!(jp.clamp_power(22, 22), 13);
    }

    #[test]
    fn frequency_is_a_hard_bound() {
        let eu = Region::Eu868.profile().unwrap();
        assert!(eu.allows_frequency(869_525_000));
        assert!(!eu.allows_frequency(868_100_000), "below the sub-band");
        assert!(!eu.allows_frequency(906_875_000), "a US carrier");
    }
}
