use conversation_records::{RadioAddress, RadioReach, text_id};
use signalman::comms_adapter::comms::{Draft, ProtocolKind};
use signalman::radio_comms::{CompanionScope, FileJournal, RadioComms};

use super::*;
use crate::radios::Keeping;

const NODE: RadioAddress = RadioAddress::Meshtastic(0x0bad_cafe);
const KIND: ProtocolKind = ProtocolKind::Meshtastic;

fn radio(desk: &Desk) -> RadioComms {
    let scope = CompanionScope::Meshtastic {
        realm: "home".into(),
        node: 0x0bad_cafe,
        channel: 0,
    };
    let journal = FileJournal::new(desk.root.path().join("radio.json"));
    RadioComms::open_companion(scope, journal).unwrap()
}

fn queue(radio: &RadioComms, text: &str) {
    let mut draft = Draft::reply_to(radio.conversation(KIND, "00000007").unwrap());
    draft.body = text.into();
    pollster::block_on(radio.model().send(&draft)).unwrap();
}

fn words(desk: &Desk, journal: Option<&RadioComms>) -> Vec<String> {
    let mut words = Vec::new();
    for (radio, texts) in desk.store.radios.elsewhere(KIND, journal) {
        assert_eq!(radio, NODE);
        words.extend(texts.into_iter().map(|text| text.text));
    }
    words.sort();
    words
}

#[test]
fn a_radio_stays_here_until_its_person_confirms_it() {
    let mere = SyntheticMere::default();
    let (desk, laptop) = (Desk::new(PERSON, 1), Desk::new(PERSON, 2));
    let journal = radio(&desk);
    desk.store.radios.attach(&journal);
    queue(&journal, "before");
    assert_eq!(desk.store.radios.keeping(&NODE), Keeping::Closed);
    let (_desk, _laptop) = (desk.share(&mere), laptop.share(&mere));
    eventually("the shared messages open", || {
        desk.store.radios.keeping(&NODE) == Keeping::Here
    });
    desk.queue("by station", 100);
    eventually("the station's message goes", || laptop.store.len() == 1);
    assert!(mere.head().of("radio").next().is_none());

    desk.store.radios.confirm(NODE);
    eventually("the radio is confirmed", || {
        desk.store.radios.keeping(&NODE) == Keeping::Everywhere
    });
    eventually("its earlier text follows", || {
        words(&laptop, None) == ["before"]
    });
    queue(&journal, "after");
    eventually("so does a new one", || {
        words(&laptop, None) == ["after", "before"]
    });
    assert!(words(&desk, Some(&journal)).is_empty());
    assert_eq!(laptop.store.radios.keeping(&NODE), Keeping::Everywhere);

    let moved = radio(&laptop);
    laptop.store.radios.attach(&moved);
    assert!(moved.records().unwrap().is_empty());
    queue(&moved, "from the laptop");
    eventually("the desk hears it without a second confirmation", || {
        words(&desk, Some(&journal)) == ["from the laptop"]
    });
    assert_eq!(journal.records().unwrap().len(), 2);
}

#[test]
fn many_texts_go_in_turn_and_change_as_the_radio_reports() {
    let mere = SyntheticMere::default();
    let desk = Desk::new(PERSON, 1);
    let journal = radio(&desk);
    for number in 0..250 {
        queue(&journal, &format!("text {number}"));
    }
    desk.store.radios.attach(&journal);
    let sharing = desk.share(&mere);
    desk.store.radios.confirm(NODE);
    eventually("all of them are kept", || {
        mere.head().of("radio").count() == 250
    });
    drop((sharing, journal));

    // Reopened, the journal does not know what became of what it handed over.
    let shared = conversation_records::radios(&mere.head()).unwrap();
    let one = shared[&NODE].values().next().unwrap().clone();
    assert_eq!(one.reach, RadioReach::Queued);
    assert!(shared[&NODE].contains_key(&text_id(&one)));
}

#[test]
fn a_word_for_another_person_or_a_refusal_confirms_nothing() {
    let mere = SyntheticMere::default();
    let desk = Desk::new(PERSON, 1);
    let journal = radio(&desk);
    desk.store.radios.attach(&journal);
    queue(&journal, "mine");
    let mut answers = vec![
        Ok(claimed([0x58; 32], &NODE)),
        Err("Djinn is locked".to_owned()),
    ];
    let shared = mere.clone();
    let claims: Claims = Box::new(move |_| answers.pop().unwrap());
    let _sharing = desk.claiming(claims, move || Ok((shared.clone(), persona(PERSON))));
    for why in ["locked", "another person"] {
        eventually("it is open", || {
            desk.store.radios.keeping(&NODE) == Keeping::Here
        });
        desk.store.radios.confirm(NODE);
        eventually("the person is told", || {
            let trouble = desk.store.radios.trouble();
            trouble.is_some_and(|trouble| trouble.contains(why))
        });
    }
    assert!(mere.head().of("radio").next().is_none());
    assert_eq!(desk.store.radios.keeping(&NODE), Keeping::Here);
}
