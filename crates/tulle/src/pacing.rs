use core::time::Duration;

use crate::lora::LoRaParams;

const MARGIN_NUMERATOR: u32 = 5;
const MARGIN_DENOMINATOR: u32 = 4;
const MARGIN_FLOOR: Duration = Duration::from_millis(250);

fn frame_cost(params: &LoRaParams, payload_len: usize, listen_first: bool) -> Duration {
    let air = params.time_on_air(payload_len);
    if !listen_first {
        return air;
    }
    let symbol = params
        .time_on_air(0)
        .div_f64(f64::from(params.preamble_syms) + 4.25);
    air + symbol * 8 + Duration::from_millis(60)
}

fn with_margin(round_trip: Duration) -> Duration {
    let padded = round_trip * MARGIN_NUMERATOR / MARGIN_DENOMINATOR;
    if padded < MARGIN_FLOOR {
        MARGIN_FLOOR
    } else {
        padded
    }
}

pub fn link_setup_retry(params: &LoRaParams, listen_first: bool) -> Duration {
    let request = frame_cost(params, 128, listen_first);
    let proof = frame_cost(params, 128, listen_first);
    with_margin(request + proof)
}

pub fn resource_retry(params: &LoRaParams, listen_first: bool) -> Duration {
    let request = frame_cost(params, 64, listen_first);
    let part = frame_cost(params, 255, listen_first);
    with_margin(request + part)
}

pub fn transfer_timeout(
    params: &LoRaParams,
    payload_len: usize,
    request_window: usize,
    listen_first: bool,
) -> Duration {
    let part_bytes = 200_usize;
    let parts = payload_len.div_ceil(part_bytes).max(1);
    let turns = parts.div_ceil(request_window.max(1));
    let carriage = frame_cost(params, part_bytes, listen_first) * parts as u32;
    let turn_overhead = resource_retry(params, listen_first) * turns as u32;
    carriage + turn_overhead
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::PhyProfile;

    fn long_fast() -> LoRaParams {
        LoRaParams::try_from(PhyProfile::meshtastic_long_fast(906_875_000)).unwrap()
    }

    fn fast() -> LoRaParams {
        let mut profile = PhyProfile::meshtastic_long_fast(906_875_000);
        profile.spreading_factor = 7;
        LoRaParams::try_from(profile).unwrap()
    }

    #[test]
    fn the_link_floor_beats_the_constant_that_failed_on_hardware() {
        let derived = link_setup_retry(&long_fast(), false);
        assert!(
            derived > Duration::from_millis(2_000),
            "derived {derived:?} must exceed the 2 s default that collided with its own proof"
        );
    }

    #[test]
    fn slower_profiles_get_longer_floors() {
        assert!(link_setup_retry(&long_fast(), false) > link_setup_retry(&fast(), false));
        assert!(resource_retry(&long_fast(), false) > resource_retry(&fast(), false));
    }

    #[test]
    fn listening_first_widens_every_floor() {
        let params = long_fast();
        assert!(link_setup_retry(&params, true) > link_setup_retry(&params, false));
        assert!(resource_retry(&params, true) > resource_retry(&params, false));
    }

    #[test]
    fn the_resource_floor_clears_a_request_and_a_full_part() {
        let params = long_fast();
        let round_trip = params.time_on_air(64) + params.time_on_air(255);
        assert!(resource_retry(&params, false) > round_trip);
    }

    #[test]
    fn fast_profiles_still_get_the_floor_margin() {
        assert!(link_setup_retry(&fast(), false) >= MARGIN_FLOOR);
        assert!(resource_retry(&fast(), false) >= MARGIN_FLOOR);
    }

    #[test]
    fn show_the_derived_floors() {
        for (label, params) in [("SF11/250k", long_fast()), ("SF7/250k", fast())] {
            for listen in [false, true] {
                println!(
                    "{label} listen={listen}: link={:?} resource={:?} timeout(4k,w1)={:?}",
                    link_setup_retry(&params, listen),
                    resource_retry(&params, listen),
                    transfer_timeout(&params, 4_096, 1, listen),
                );
            }
        }
    }

    #[test]
    fn transfer_timeout_scales_with_payload_and_window() {
        let params = long_fast();
        assert!(
            transfer_timeout(&params, 4_096, 1, false) > transfer_timeout(&params, 1_024, 1, false)
        );
        assert!(
            transfer_timeout(&params, 4_096, 4, false) < transfer_timeout(&params, 4_096, 1, false)
        );
    }
}
