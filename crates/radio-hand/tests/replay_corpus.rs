use radio_hand::replay::{encode_actions, encode_nothing, replay_node, to_hex};
use retinue::announce::{AnnounceBlob, RAND_HASH_LEN};
use retinue::packet::Packet;

const NOW: u64 = 1_000;

const IFACE: u32 = 0;

const SEED: [u8; RAND_HASH_LEN] = [0xA5; RAND_HASH_LEN];

fn fixture(name: &str) -> Vec<u8> {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../retinue/tests/fixtures/");
    std::fs::read(format!("{path}{name}")).unwrap_or_else(|e| panic!("missing fixture {name}: {e}"))
}

fn hex(bytes: &[u8]) -> String {
    let mut out = vec![0_u8; bytes.len() * 2];
    let written = to_hex(bytes, &mut out);
    String::from_utf8(out[..written].to_vec()).unwrap()
}

fn ingest(name: &str) -> String {
    let raw = fixture(name);
    let mut node = replay_node::<32, 8, 4>();
    let Ok(packet) = Packet::decode(&raw) else {
        return hex(&encode_nothing());
    };
    hex(&encode_actions(&node.ingest(IFACE, &packet, NOW)))
}

const NOTHING: &str = "01000000";

const CORPUS: &[(&str, &str)] = &[
    (
        "announce_plain.bin",
        "0101000002a8725a7e212dace39e9f99a8ac5da28c",
    ),
    (
        "announce_appdata.bin",
        "0101000002a8725a7e212dace39e9f99a8ac5da28c",
    ),
    (
        "announce_ratchet.bin",
        "0101000002a8725a7e212dace39e9f99a8ac5da28c",
    ),
    (
        "announce_ratchet_appdata.bin",
        "0101000002a8725a7e212dace39e9f99a8ac5da28c",
    ),
    ("announce_invalid_signature.bin", NOTHING),
    ("announce_invalid_pubkey.bin", NOTHING),
    ("announce_invalid_desthash.bin", NOTHING),
    ("announce_invalid_namehash.bin", NOTHING),
    ("announce_invalid_randhash.bin", NOTHING),
    ("announce_invalid_appdata.bin", NOTHING),
    ("link_proof.bin", NOTHING),
    ("link_rns_data.bin", NOTHING),
];

#[test]
fn the_corpus_produces_the_committed_actions() {
    for (name, expected) in CORPUS {
        assert_eq!(&ingest(name), expected, "fixture {name}");
    }
}

#[test]
fn a_first_poll_announces_reproducibly() {
    let mut node = replay_node::<32, 8, 4>();
    let blob = AnnounceBlob::from_wire(SEED);
    let actions = node.poll(NOW, IFACE, Some(&blob));
    assert_eq!(hex(&encode_actions(&actions)), POLL_ANNOUNCE);
}

const POLL_ANNOUNCE: &str = concat!(
    "010100000100000000a7000100185efd55eca87398a50cdc3a78979a8b007b4e909bbe7ffe44c465a2200",
    "37d608ee35897d31ef972f07f74892cb0f73f13d04ab232742bb4ab3a1368bd4615e4e6d0224ab71a016b",
    "af8520a332c9778737bdbdf263608fdbc917efa5a5a5a5a5a5a5a5a5a55d7adf1ffe04f05c9f8b50abe3c",
    "4104d39442d4c27af73197adf6fc6b2de80c95e88a6f1ed83490bceb4860b7a910568b5995e7741826090",
    "057178a6fd6c8900",
);

#[test]
fn print_the_board_script() {
    for (name, expected) in CORPUS {
        println!("replay {NOW} {}", hex(&fixture(name)));
        println!("  expect actions {expected}");
    }
    println!("replay poll {NOW} {}", hex(&SEED));
    println!("  expect actions {POLL_ANNOUNCE}");
}
