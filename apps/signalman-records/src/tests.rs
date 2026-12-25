use gaz::{Endpoint, EndpointKind, TypedKey};
use insigne::DerivedKeyAttestation;
use mere_records::changes::{ByRecord, judged_over};
use mere_records::keyed::Conflict;
use personae::reticulum::ReticulumStationMaterial;
use personae::{IdentityProvider, InMemoryProvider};
use retinue::identity::PrivateIdentity;
use serde_json::json;
use signalman_messages::voice::{VoiceClip, VoiceEncoding};
use signalman_messages::{
    MessageEvent, MessageId, MessagePeer, MessageStatus, MessageTransport, QueuedReason,
    TextMessage, VoiceMessage,
};

use super::*;

mod radios;

const PERSON: [u8; 32] = [0x31; 32];
const PEER: MessagePeer = MessagePeer {
    destination: [7; 16],
    identity: Some([8; 32]),
};

fn station(person: [u8; 32], device: &[u8]) -> (Account, PrivateIdentity) {
    let provider = InMemoryProvider::from_seed(person);
    let material = ReticulumStationMaterial::derive(&provider, device).unwrap();
    let identity = PrivateIdentity::from_secret_bytes(&material.secret_bytes());
    let claim = claim(person, &identity);
    (Account::link(&identity, claim).unwrap(), identity)
}

fn claim(person: [u8; 32], station: &PrivateIdentity) -> DerivedKeyAttestation {
    let salt = AccountId::of(station.public()).salt();
    let provider = InMemoryProvider::from_seed(person);
    provider.attest_derived_key(&salt).unwrap()
}

fn clip() -> VoiceClip {
    VoiceClip::encode_pcm(&[1_000; 1_440], VoiceEncoding::Lpc10).unwrap()
}

fn contact(name: &str) -> Contact {
    Contact::new(name, TypedKey::ed25519([8; 32]))
}

fn reticulum(address: &str) -> Endpoint {
    Endpoint::new(EndpointKind::Other("reticulum".into()), address)
}

fn handed() -> MessageStatus {
    MessageStatus::HandedToRadio {
        transport_id: [9; 32],
        mode: MessageTransport::Data,
    }
}

/// One queued text, one received text and one queued voice message.
fn book(local: MessagePeer) -> MessageBook {
    let text = TextMessage::compose_titled(local, PEER, 1_700_000_000_123, "Hi", "hello").unwrap();
    let back = TextMessage::compose(PEER, local, 1_700_000_000_500, "back").unwrap();
    let voice = VoiceMessage::compose(local, PEER, 1_700_000_001_001, clip()).unwrap();
    let events = [
        MessageEvent::OutgoingQueued {
            message: text.clone().into(),
            reason: QueuedReason::Offline,
            observed_unix_ms: 10,
        },
        MessageEvent::IncomingReceived {
            message: back.into(),
            transport_id: [3; 32],
            mode: MessageTransport::Resource,
            observed_unix_ms: 11,
        },
        MessageEvent::OutgoingQueued {
            message: voice.into(),
            reason: QueuedReason::WaitingForPeer,
            observed_unix_ms: 12,
        },
        MessageEvent::StatusChanged {
            id: text.id,
            status: handed(),
            observed_unix_ms: 20,
        },
    ];
    MessageBook::replay(&events).unwrap()
}

fn records(device: &[u8]) -> (Records, AccountId, MessageBook) {
    let (account, _) = station(PERSON, device);
    let mut records = Records::default();
    put_account(&mut records, &account).unwrap();
    let id = account.id();
    let book = book(account.peer());
    for message in book.iter() {
        assert_eq!(put_message(&mut records, message).unwrap(), id);
    }
    let voiced = |one: &&MessageRecord| one.message.voice().is_some();
    let spoken = book.iter().find(voiced).unwrap().message.id();
    put_voice(&mut records, id, spoken, json!({"blob": 1}));
    put_contact(&mut records, &contact("Alice"), 5).unwrap();
    validate(&records).unwrap();
    (records, id, book)
}

fn first(book: &MessageBook) -> MessageId {
    book.iter().next().unwrap().message.id()
}

fn scope() -> PersonaScope {
    PersonaScope::new("person")
}

fn changed(records: &Records, key: &str, change: impl FnOnce(&mut Value)) -> Records {
    let mut records = records.clone();
    change(records.0.get_mut(key).unwrap());
    records
}

fn key_of(records: &Records, kind: &str) -> String {
    let mut keys = records.0.keys();
    keys.find(|key| key.starts_with(kind)).unwrap().clone()
}

#[test]
fn a_book_round_trips_through_a_graph() {
    let (records, _, book) = records(b"desk");
    let mut graph = mere_test_surface::Surface::default();
    write(&mut graph, &records).unwrap();
    let held = read(&graph).unwrap();
    assert_eq!(held, records);
    let bytes = clip().encoded().to_vec();
    let joined = join(&held, scope(), |id| {
        (*id == ClipId::of(&bytes)).then(|| bytes.clone())
    })
    .unwrap();
    assert_eq!(joined.book, book);
    assert_eq!(joined.contacts.iter().next(), Some(&contact("Alice")));
}

#[test]
fn a_clip_that_is_not_here_keeps_its_facts_and_will_not_play() {
    let (records, ..) = records(b"desk");
    let joined = join(&records, scope(), |_| None).unwrap();
    let mut voices = joined
        .book
        .iter()
        .filter_map(|record| record.message.voice());
    let voice = voices.next().unwrap();
    assert_eq!(voice.facts(), clip().facts());
    assert!(!voice.clip.is_here());
    assert!(voice.clip.decode().is_err());
    let other = VoiceClip::encode_pcm(&[2_000; 1_440], VoiceEncoding::Lpc10).unwrap();
    let wrong = join(&records, scope(), |_| Some(other.encoded().to_vec()));
    assert!(wrong.unwrap_err().contains("another clip"));
}

#[test]
fn a_station_is_the_persons_only_when_both_say_so() {
    let (account, desk) = station(PERSON, b"desk");
    assert_eq!(account.id(), AccountId::of(desk.public()));
    assert_eq!(
        account.peer().identity,
        Some(*desk.public().ed25519_bytes())
    );
    let (laptop, other) = station(PERSON, b"laptop");
    let borrowed = Account::link(&desk, claim(PERSON, &other));
    assert!(borrowed.unwrap_err().contains("not claimed"));

    let (records, id, _) = records(b"desk");
    let key = format!("account/reticulum/{id}");
    let accepted = value(&laptop).unwrap()["accepted"].clone();
    let unaccepted = changed(&records, &key, |body| body["accepted"] = accepted);
    assert!(validate(&unaccepted).unwrap_err().contains("not accepted"));
    let forged = changed(&records, &key, |body| {
        body["claimed"]["master"] = value(&[4_u8; 32]).unwrap();
    });
    assert!(validate(&forged).unwrap_err().contains("not claimed"));
    let moved = changed(&records, &key, |body| *body = value(&laptop).unwrap());
    assert!(validate(&moved).unwrap_err().contains("another account"));
}

#[test]
fn a_second_persons_station_is_refused() {
    let (mut records, ..) = records(b"desk");
    put_account(&mut records, &station(PERSON, b"laptop").0).unwrap();
    validate(&records).unwrap();
    put_account(&mut records, &station([0x32; 32], b"laptop").0).unwrap();
    assert!(
        validate(&records)
            .unwrap_err()
            .contains("more than one person")
    );
}

#[test]
fn broken_records_are_refused() {
    let (records, account, book) = records(b"desk");
    let text = format!("{account}/{}", hex::encode(first(&book).0));
    let message = format!("message/{text}");
    let edited = changed(&records, &message, |body| {
        body["content"]["text"]["text"] = "bye".into();
    });
    assert!(validate(&edited).is_err());

    for missing in [
        key_of(&records, "account/"),
        key_of(&records, "voice/"),
        format!("status/{text}"),
        message,
    ] {
        let mut broken = records.clone();
        broken.0.remove(&missing);
        assert!(validate(&broken).is_err(), "{missing}");
    }
    let turned = changed(&records, &format!("status/{text}"), |body| {
        body["state"] = json!({"received": {"id": hex::encode([1; 32]), "mode": "Data"}});
    });
    assert!(validate(&turned).unwrap_err().contains("other direction"));

    let mut stray = records.clone();
    stray.0.insert("draft".into(), json!("text"));
    assert!(validate(&stray).is_err());
    let mut unused = records;
    put_voice(&mut unused, account, first(&book), json!({}));
    assert!(validate(&unused).is_err());
}

#[test]
fn two_devices_messages_are_both_kept() {
    let (desk, ..) = records(b"desk");
    let (laptop, ..) = records(b"laptop");
    let shared = [Records::default()];
    let merged = Conversations.merge(&shared, &desk, &laptop).unwrap();
    assert_eq!(merged.of("account").count(), 2);
    assert_eq!(merged.of("message").count(), 6);
    let turned = Conversations.merge(&shared, &laptop, &desk).unwrap();
    assert_eq!(merged, turned);
}

#[test]
fn the_status_further_along_wins() {
    let (shared, account, book) = records(b"desk");
    let id = first(&book);
    let with = |status: &MessageStatus, at| {
        let mut records = shared.clone();
        put_status(&mut records, account, id, status, at).unwrap();
        records
    };
    let accepted = with(&MessageStatus::AcceptedByPropagationNode, 30);
    let failed = with(&MessageStatus::Failed("gone".into()), 40);
    let queued = with(&MessageStatus::Queued(QueuedReason::Offline), 50);
    let base = [shared.clone()];
    let merge = |a, b| Conversations.merge(&base, a, b).unwrap();
    assert_eq!(merge(&accepted, &failed), accepted);
    assert_eq!(merge(&failed, &accepted), accepted);
    assert_eq!(merge(&queued, &failed), failed);
}

#[test]
fn a_contact_edited_twice_keeps_every_address() {
    let (shared, ..) = records(b"desk");
    let with = |contact: Contact, at| {
        let mut records = shared.clone();
        put_contact(&mut records, &contact, at).unwrap();
        records
    };
    let desk = with(contact("Al").with_endpoint(reticulum("aa")), 6);
    let laptop = with(contact("Ally").with_endpoint(reticulum("bb")), 7);
    let base = [shared.clone()];
    let merged = Conversations.merge(&base, &desk, &laptop).unwrap();
    assert_eq!(merged, Conversations.merge(&base, &laptop, &desk).unwrap());
    let joined = join(&merged, scope(), |_| None).unwrap();
    let held = joined.contacts.iter().next().unwrap();
    assert_eq!(held.petname, "Ally");
    assert!(held.find_endpoint("aa").is_some() && held.find_endpoint("bb").is_some());

    let mut removed = shared.clone();
    assert!(remove_contact(&mut removed, contact("Alice").anchor()));
    assert_eq!(Conversations.merge(&base, &removed, &desk).unwrap(), desk);
    assert_eq!(
        Conversations.merge(&base, &removed, &shared).unwrap(),
        removed
    );
}

#[test]
fn an_unknown_record_on_both_sides_is_a_conflict() {
    let (mut desk, ..) = records(b"desk");
    let mut laptop = desk.clone();
    desk.0.insert("draft".into(), json!(1));
    laptop.0.insert("draft".into(), json!(2));
    let merged = Conversations.merge(&[Records::default()], &desk, &laptop);
    assert!(matches!(merged, Err(Conflict::Records(_))));
}

#[test]
fn a_message_between_two_own_stations_is_shown_once() {
    let (desk, laptop) = (station(PERSON, b"desk").0, station(PERSON, b"laptop").0);
    let text = TextMessage::compose(desk.peer(), laptop.peer(), 1_700_000_000_000, "note").unwrap();
    let mut records = Records::default();
    let events = [
        MessageEvent::OutgoingQueued {
            message: text.clone().into(),
            reason: QueuedReason::Offline,
            observed_unix_ms: 10,
        },
        MessageEvent::IncomingReceived {
            message: text.into(),
            transport_id: [3; 32],
            mode: MessageTransport::Data,
            observed_unix_ms: 11,
        },
    ];
    for (account, event) in [&desk, &laptop].into_iter().zip(events) {
        put_account(&mut records, account).unwrap();
        for message in MessageBook::replay(&[event]).unwrap().iter() {
            put_message(&mut records, message).unwrap();
        }
    }
    validate(&records).unwrap();
    assert_eq!(records.of("message").count(), 2);
    let joined = join(&records, scope(), |_| None).unwrap();
    let mut shown = joined.book.iter();
    assert_eq!(shown.next().unwrap().direction, MessageDirection::Outgoing);
    assert!(shown.next().is_none());
}

#[test]
fn a_save_is_judged_by_what_it_changes() {
    let (desk, ..) = records(b"desk");
    let (laptop, ..) = records(b"laptop");
    let (stranger, _) = station([0x32; 32], b"laptop");
    let mut other = Records::default();
    put_account(&mut other, &stranger).unwrap();
    other.0.insert("draft".into(), json!(1));
    let mut pool = vec![other];
    for device in [&desk, &laptop] {
        let mut whole: BTreeMap<&str, Records> = BTreeMap::new();
        for (key, body) in &device.0 {
            let set = whole.entry(Conversations.together(key)).or_default();
            set.0.insert(key.clone(), body.clone());
        }
        pool.extend(whole.into_values());
    }
    for start in [Records::default(), desk, laptop] {
        let accepted = judged_over(&VOCABULARY, &Conversations, &start, &pool, 200);
        assert!(accepted > 20 && accepted < 190, "{accepted}");
    }
}
