use retinue::command::{Refusal, Verifier};
use retinue::hash::AddressHash;
use retinue::identity::{IDENTITY_LEN, PrivateIdentity};

const NODE: AddressHash = AddressHash::from_bytes([0x0a; 16]);

fn operator(fill: u8) -> PrivateIdentity {
    let mut secret = [0u8; IDENTITY_LEN];
    secret[..32].fill(fill);
    secret[32..].fill(fill ^ 0xff);
    PrivateIdentity::from_secret_bytes(&secret)
}

fn seeds() -> Vec<(String, Vec<u8>)> {
    let dir = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../fuzz/seeds/retinue-command-accept"
    );
    let mut found: Vec<(String, Vec<u8>)> = std::fs::read_dir(dir)
        .unwrap_or_else(|e| panic!("cannot read the seed corpus at {dir}: {e}"))
        .map(|entry| entry.expect("readable dir entry").path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "seed"))
        .map(|path| {
            let name = path
                .file_name()
                .expect("named file")
                .to_string_lossy()
                .into_owned();
            (name, std::fs::read(&path).expect("readable seed"))
        })
        .collect();
    found.sort_by(|a, b| a.0.cmp(&b.0));
    found
}

#[test]
fn every_seed_still_reaches_the_verifier_and_is_accepted() {
    let seeds = seeds();
    assert!(!seeds.is_empty(), "the command fuzz corpus is empty");

    for (name, seed) in seeds {
        let (selector, body) = seed.split_first().expect("seed carries a selector byte");
        assert_eq!(
            *selector, 0,
            "{name}: seed does not select the raw-bytes branch"
        );

        let trusted = operator(0x11);
        let mut verifier: Verifier<4> = Verifier::new(NODE);
        verifier
            .authorize(*trusted.public())
            .expect("allowlist has room");

        let accepted = verifier
            .accept(body)
            .unwrap_or_else(|e| panic!("{name}: seed no longer verifies ({e:?}). Regenerate it."));
        assert_eq!(accepted.key_id, trusted.hash(), "{name}");

        assert_eq!(
            verifier.accept(body).err(),
            Some(Refusal::CounterReplayed),
            "{name}"
        );
    }
}
