use radio_face::{LocalStatus, RadioProfile, Text};
use selvage::PhyProfile;

pub fn apply_profile(status: &mut LocalStatus, profile: PhyProfile) {
    status.profile = RadioProfile {
        frequency_hz: Some(profile.frequency_hz),
        bandwidth_hz: Some(profile.bandwidth_hz),
        spreading_factor: Some(profile.spreading_factor),
        coding_rate_denominator: Some(profile.coding_rate_denominator),
        tx_power_dbm: Some(profile.tx_power_dbm),
        sync_word: Some(profile.sync_word),
        name: Text::from_truncated("HOST"),
    };
}
