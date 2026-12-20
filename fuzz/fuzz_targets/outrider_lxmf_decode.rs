#![no_main]
#![forbid(unsafe_code)]

use libfuzzer_sys::fuzz_target;
use outrider::portable::{Payload, decode, encode_payload};

const FIXTURE: &[u8] = include_bytes!("../seeds/outrider-lxmf-decode/stock-0-9-6.seed");

fn mutate(message: &mut [u8], bytes: &[u8]) {
    if message.is_empty() {
        return;
    }
    for (index, byte) in bytes.iter().take(12).enumerate() {
        let offset = (usize::from(*byte) + index * 31) % message.len();
        message[offset] ^= byte.rotate_left((index % 8) as u32);
    }
}

fuzz_target!(|input: &[u8]| {
    let Some((&selector, body)) = input.split_first() else {
        return;
    };

    let message = match selector & 0b11 {
        0 => body.to_vec(),
        1 => FIXTURE.to_vec(),
        2 => {
            let mut wire = FIXTURE.to_vec();
            mutate(&mut wire, body);
            wire
        }
        _ => {
            let mut payload = Payload::text(1_753_603_200.5, b"t", body);
            if !body.is_empty() {
                payload.fields = body.to_vec();
            }
            let Ok(encoded) = encode_payload(&payload, false) else {
                return;
            };
            let mut wire = vec![0_u8; 96];
            wire.extend_from_slice(&encoded);
            mutate(&mut wire, body);
            wire
        }
    };

    if let Ok(decoded) = decode(&message) {
        let _ = encode_payload(&decoded.payload, decoded.payload.stamp.is_some());
        let _ = decoded.signing_bytes();
    }
});
