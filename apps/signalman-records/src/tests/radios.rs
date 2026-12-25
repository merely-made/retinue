use super::*;

const NODE: RadioAddress = RadioAddress::Meshtastic(0x0bad_cafe);

fn radio(person: [u8; 32], address: RadioAddress) -> RadioAccount {
    let provider = InMemoryProvider::from_seed(person);
    let claimed = provider.attest_derived_key(&address.salt()).unwrap();
    RadioAccount::new(address, claimed).unwrap()
}

fn sent(id: u64, reach: RadioReach) -> RadioText {
    RadioText {
        realm: "home".into(),
        channel: Some(0),
        peer: "00000007".into(),
        author: None,
        id: format!("out-{id}"),
        at_unix_ms: Some(1_700_000_000_000 + id),
        text: "on my way".into(),
        reach,
    }
}

fn heard(peer: &str, author: &str) -> RadioText {
    RadioText {
        peer: peer.into(),
        author: Some(author.into()),
        reach: RadioReach::Received,
        ..sent(1, RadioReach::Queued)
    }
}

fn confirmed() -> Records {
    let mut records = Records::default();
    put_account(&mut records, &station(PERSON, b"desk").0).unwrap();
    put_radio(&mut records, &radio(PERSON, NODE)).unwrap();
    records
}

#[test]
fn a_radio_and_its_texts_come_back_as_they_went() {
    let mut records = confirmed();
    let texts = [
        sent(1, RadioReach::Queued),
        sent(2, RadioReach::Failed("no route".into())),
        heard("00000007", "00000007"),
        heard(EVERYONE, "00000009"),
    ];
    for text in &texts {
        put_radio_text(&mut records, &NODE, text).unwrap();
    }
    let core = RadioAddress::MeshCore([5; 32]);
    put_radio(&mut records, &radio(PERSON, core)).unwrap();
    validate(&records).unwrap();
    let joined = join(&records, scope(), |_| None).unwrap();
    assert_eq!(joined.accounts.len(), 1);
    assert_eq!(
        joined.radios.keys().copied().collect::<Vec<_>>(),
        [NODE, core]
    );
    assert_eq!(joined.radios[&NODE].len(), 4);
    for text in texts {
        assert_eq!(joined.radios[&NODE][&text_id(&text)], text);
    }
}

#[test]
fn a_radio_needs_its_persons_word_and_a_text_needs_its_radio() {
    let elsewhere = InMemoryProvider::from_seed(PERSON);
    let other = RadioAddress::Meshtastic(8).salt();
    let claimed = elsewhere.attest_derived_key(&other).unwrap();
    assert!(RadioAccount::new(NODE, claimed).is_err());

    let mut records = confirmed();
    put_radio_text(&mut records, &NODE, &sent(1, RadioReach::Handed)).unwrap();
    validate(&records).unwrap();
    let mut unconfirmed = records.clone();
    unconfirmed.0.remove(&format!("account/{NODE}"));
    assert!(validate(&unconfirmed).is_err());
    let mut moved = records.clone();
    let word = moved.0.remove(&format!("account/{NODE}")).unwrap();
    moved.0.insert("account/meshtastic/00000008".into(), word);
    assert!(validate(&moved).is_err());

    let mut strangers = confirmed();
    let theirs = radio([0x32; 32], RadioAddress::Meshtastic(8));
    put_radio(&mut strangers, &theirs).unwrap();
    assert!(validate(&strangers).is_err());

    let rewritten = changed(&records, &key_of(&records, "radio/"), |text| {
        text["text"] = json!("never said")
    });
    assert!(validate(&rewritten).is_err());
}

#[test]
fn a_text_a_radio_could_not_carry_is_refused() {
    type Change = fn(&mut RadioText);
    let changes: [Change; 8] = [
        |text| text.text.clear(),
        |text| text.text = "x".repeat(233),
        |text| text.channel = None,
        |text| text.channel = Some(8),
        |text| text.peer = "7".into(),
        |text| text.realm = "a/b c".into(),
        |text| text.author = Some("00000009".into()),
        |text| text.reach = RadioReach::Received,
    ];
    for change in changes {
        let mut text = sent(1, RadioReach::Queued);
        change(&mut text);
        assert!(text.check(&NODE).is_err(), "{text:?}");
    }
    for address in [
        "meshtastic/00000000",
        "meshtastic/ffffffff",
        "meshtastic/BADCAFE0",
        "meshcore/00",
    ] {
        assert!(address.parse::<RadioAddress>().is_err(), "{address}");
    }
}

#[test]
fn two_devices_keep_every_text_and_the_one_further_along() {
    let mut base = confirmed();
    let text = sent(1, RadioReach::Queued);
    put_radio_text(&mut base, &NODE, &text).unwrap();
    let (mut desk, mut laptop) = (base.clone(), base.clone());
    let done = sent(1, RadioReach::Acknowledged);
    put_radio_text(&mut desk, &NODE, &done).unwrap();
    put_radio_text(&mut laptop, &NODE, &sent(1, RadioReach::Handed)).unwrap();
    put_radio_text(&mut laptop, &NODE, &heard("00000007", "00000007")).unwrap();
    let merged = Conversations.merge(&[base], &desk, &laptop).unwrap();
    validate(&merged).unwrap();
    let radios = radios(&merged).unwrap();
    assert_eq!(radios[&NODE].len(), 2);
    assert_eq!(radios[&NODE][&text_id(&text)], done);
}
