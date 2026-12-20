use retinue::artifact::{self, Error};
use retinue::hash::AddressHash;
use retinue::identity::PrivateIdentity;
use retinue::msgpack::Value;

struct Case {
    name: String,
    secret: [u8; 64],
    message: Vec<u8>,
    embed: bool,
    metadata: Vec<(String, Value)>,
    artifact: Vec<u8>,
}

fn cases() -> Vec<Case> {
    [
        ("1.5.2", "rns_signed_artifact.json"),
        ("1.5.4", "rns_signed_artifact_1_5_4.json"),
    ]
    .into_iter()
    .flat_map(|(version, filename)| fixture_cases(version, filename))
    .collect()
}

fn fixture_cases(version: &str, filename: &str) -> Vec<Case> {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(filename);
    let raw = std::fs::read_to_string(path).unwrap_or_else(|e| {
        panic!("missing signed-artifact fixture: {e}. Run oracle/capture_signed_artifact.py.")
    });
    let fixture: serde_json::Value = serde_json::from_str(&raw).expect("fixture is json");
    assert_eq!(fixture["rnid_version"], format!("rnid {version}"));
    assert_eq!(fixture["cases"].as_array().expect("cases array").len(), 6);

    fixture["cases"]
        .as_array()
        .expect("cases array")
        .iter()
        .map(|case| {
            let mut secret = [0u8; 64];
            hex::decode_to_slice(case["secret_hex"].as_str().expect("secret"), &mut secret)
                .expect("valid hex secret");
            Case {
                name: format!("RNS {version}: {}", case["name"].as_str().expect("name")),
                secret,
                message: case["message_utf8"]
                    .as_str()
                    .expect("message")
                    .as_bytes()
                    .to_vec(),
                embed: case["embed"].as_bool().expect("embed"),
                metadata: case["metadata"]
                    .as_array()
                    .expect("metadata array")
                    .iter()
                    .map(|entry| {
                        let key = entry["key"].as_str().expect("key").to_string();
                        let literal = entry["literal"].as_str().expect("literal");
                        (
                            key,
                            value_of(entry["type"].as_str().expect("type"), literal),
                        )
                    })
                    .collect(),
                artifact: hex::decode(case["artifact_hex"].as_str().expect("artifact"))
                    .expect("valid hex artifact"),
            }
        })
        .collect()
}

fn value_of(kind: &str, literal: &str) -> Value {
    match kind {
        "str" => Value::Str(literal.to_string()),
        "uint" => Value::Uint(literal.parse().expect("integer literal")),
        "bool" => Value::Bool(literal == "True"),
        "str_list" => Value::Array(
            literal
                .split(',')
                .map(|item| Value::Str(item.trim().to_string()))
                .collect(),
        ),
        other => panic!("fixture uses an unmodelled metadata type: {other}"),
    }
}

#[test]
fn every_captured_artifact_is_reproduced_byte_for_byte() {
    let cases = cases();
    assert!(!cases.is_empty(), "fixture holds no cases");
    for case in &cases {
        let signer = PrivateIdentity::from_secret_bytes(&case.secret);
        let borrowed: Vec<(&str, Value)> = case
            .metadata
            .iter()
            .map(|(key, value)| (key.as_str(), value.clone()))
            .collect();
        let built = artifact::create(&signer, &case.message, case.embed, &borrowed)
            .unwrap_or_else(|e| panic!("{}: create failed: {e}", case.name));
        assert_eq!(
            hex::encode(&built),
            hex::encode(&case.artifact),
            "{} did not reproduce the captured bytes",
            case.name
        );
    }
}

#[test]
fn every_captured_artifact_validates_and_says_what_rns_put_in_it() {
    for case in &cases() {
        let signer = PrivateIdentity::from_secret_bytes(&case.secret);
        let supplied = (!case.embed).then_some(case.message.as_slice());
        let validated = artifact::validate(&case.artifact, supplied, Some(signer.hash()))
            .unwrap_or_else(|e| panic!("{}: validate failed: {e}", case.name));

        assert_eq!(validated.signer.hash(), signer.hash(), "{}", case.name);
        assert_eq!(
            validated.signer.to_public_bytes(),
            signer.public().to_public_bytes(),
            "{}",
            case.name
        );
        assert_eq!(validated.metadata, case.metadata, "{}", case.name);
        if case.embed {
            assert_eq!(
                validated.embedded_message.as_deref(),
                Some(case.message.as_slice()),
                "{}",
                case.name
            );
        } else {
            assert!(validated.embedded_message.is_none(), "{}", case.name);
        }
    }
}

#[test]
fn a_captured_artifact_refuses_the_wrong_message_and_the_wrong_signer() {
    for case in &cases() {
        let elsewhere = AddressHash::from_bytes([0x55; 16]);
        assert_eq!(
            artifact::validate(&case.artifact, None, Some(elsewhere)),
            Err(Error::UnexpectedSigner),
            "{}",
            case.name
        );
        assert_eq!(
            artifact::validate(&case.artifact, Some(b"not the message"), None),
            Err(Error::MessageMismatch),
            "{}",
            case.name
        );

        let mut forged = case.artifact.clone();
        forged[0] ^= 0x01;
        let supplied = (!case.embed).then_some(case.message.as_slice());
        assert_eq!(
            artifact::validate(&forged, supplied, None),
            Err(Error::BadSignature),
            "{}",
            case.name
        );
    }
}
