use radio_hand::rnode::{self, Command, cmd};
use selvage::kiss;
use serde_json::Value;

const UNSOLICITED: [u8; 3] = [0x25, 0x26, 0x27];

fn fixture() -> Value {
    let path = format!(
        "{}/../tulle/tests/fixtures/rnode_serial_capture.json",
        env!("CARGO_MANIFEST_DIR")
    );
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

fn hex(s: &str) -> Vec<u8> {
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
        .collect()
}

fn frames(cap: &Value, direction: &str) -> Vec<Vec<u8>> {
    let bytes: Vec<u8> = cap["events"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| e["dir"] == direction)
        .flat_map(|e| hex(e["hex"].as_str().unwrap()))
        .collect();

    let mut deframer = kiss::Deframer::<1024>::new();
    let mut out = Vec::new();
    for byte in bytes {
        if deframer.push(byte) {
            out.push(deframer.frame().to_vec());
        }
    }
    out
}

fn our_answer(frame: &[u8]) -> Option<Vec<u8>> {
    let command = rnode::decode(frame)?;
    let (marker, payload) = rnode::answer(&command)?;
    let mut out = [0_u8; 64];
    let len = rnode::encode(marker, &payload, &mut out)?;
    Some(out[..len].to_vec())
}

fn contents(wire: &[u8]) -> Vec<u8> {
    let mut deframer = kiss::Deframer::<1024>::new();
    let mut out = Vec::new();
    for &byte in wire {
        if deframer.push(byte) {
            out = deframer.frame().to_vec();
        }
    }
    out
}

#[test]
fn every_command_the_oracle_sent_is_one_this_device_knows() {
    let cap = fixture();
    for frame in frames(&cap, "host->rnode") {
        let command = rnode::decode(&frame).expect("a captured frame is never empty");
        assert!(
            !matches!(command, Command::Unhandled(_)),
            "unhandled command 0x{:02x} in the capture",
            frame[0],
        );
    }
}

#[test]
fn our_answers_match_the_oracle_device_frame_for_frame() {
    let cap = fixture();
    let asked = frames(&cap, "host->rnode");
    let answered: Vec<Vec<u8>> = frames(&cap, "rnode->host")
        .into_iter()
        .filter(|frame| !UNSOLICITED.contains(&frame[0]))
        .collect();

    let mut theirs = answered.iter();
    let mut compared = 0;
    for frame in &asked {
        if frame[0] == cmd::RADIO_STATE || frame[0] == cmd::DATA {
            continue;
        }
        let ours = our_answer(frame).expect("every probe and setting is answered");
        let theirs = theirs.next().expect("the capture answered every one");
        assert_eq!(
            contents(&ours),
            *theirs,
            "answer to 0x{:02x} differs from the oracle",
            frame[0],
        );
        compared += 1;
    }
    assert!(
        compared >= 9,
        "detect, three probes, five settings: {compared}"
    );
}

#[test]
fn the_frequency_echo_escapes_the_delimiter_inside_it() {
    let command = rnode::decode(&[cmd::FREQUENCY, 0x36, 0x89, 0xca, 0xc0]).unwrap();
    let (marker, payload) = rnode::answer(&command).unwrap();
    let mut out = [0_u8; 32];
    let len = rnode::encode(marker, &payload, &mut out).unwrap();

    assert_eq!(
        &out[..len],
        &[
            kiss::FEND,
            cmd::FREQUENCY,
            0x36,
            0x89,
            0xca,
            kiss::FESC,
            kiss::TFEND,
            kiss::FEND
        ],
    );
    assert_eq!(
        contents(&out[..len]),
        vec![cmd::FREQUENCY, 0x36, 0x89, 0xca, 0xc0]
    );
}

#[test]
fn the_captured_settings_rebuild_the_profile_the_host_asked_for() {
    let cap = fixture();
    let mut pending = rnode::Pending::new();
    for frame in frames(&cap, "host->rnode") {
        if let Some(command) = rnode::decode(&frame) {
            pending.accept(&command);
        }
    }

    let profile = pending.profile().expect("the capture sets every field");
    let wanted = &cap["config"];
    assert_eq!(
        profile.frequency_hz as u64,
        wanted["frequency"].as_u64().unwrap()
    );
    assert_eq!(
        profile.bandwidth_hz as u64,
        wanted["bandwidth"].as_u64().unwrap()
    );
    assert_eq!(
        u64::from(profile.spreading_factor),
        wanted["spreadingfactor"].as_u64().unwrap()
    );
    assert_eq!(
        u64::from(profile.coding_rate_denominator),
        wanted["codingrate"].as_u64().unwrap()
    );
    assert_eq!(
        profile.tx_power_dbm as i64,
        wanted["txpower"].as_i64().unwrap()
    );

    assert_eq!(profile.sync_word, rnode::SYNC_WORD);
    assert_eq!(profile.preamble_symbols, rnode::PREAMBLE_SYMBOLS);
    assert!(profile.explicit_header && profile.crc && !profile.invert_iq);
}

#[test]
fn the_captured_transmit_fits_the_air_frame() {
    let cap = fixture();
    let sent: Vec<Vec<u8>> = frames(&cap, "host->rnode")
        .into_iter()
        .filter(|frame| frame[0] == cmd::DATA)
        .collect();

    assert!(!sent.is_empty(), "the capture transmits at least once");
    for frame in sent {
        let packet = &frame[1..];
        assert!(
            packet.len() <= rnode::MAX_AIR_FRAME,
            "a {}-byte packet does not fit {}",
            packet.len(),
            rnode::MAX_AIR_FRAME,
        );
    }
}

#[test]
fn the_receive_triplet_encodes_as_the_capture_did() {
    let mut out = [0_u8; 8];

    let len = rnode::encode(cmd::STAT_RSSI, &[rnode::rssi_wire(-60)], &mut out).unwrap();
    assert_eq!(&out[..len], &[kiss::FEND, cmd::STAT_RSSI, 0x61, kiss::FEND]);

    let len = rnode::encode(cmd::STAT_SNR, &[rnode::snr_wire(14)], &mut out).unwrap();
    assert_eq!(&out[..len], &[kiss::FEND, cmd::STAT_SNR, 56, kiss::FEND]);
}
