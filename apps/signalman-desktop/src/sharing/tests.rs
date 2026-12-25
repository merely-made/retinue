use std::sync::atomic::AtomicUsize;
use std::time::Instant;

use conversation_records::{Account, AccountId, RadioAddress};
use domain_store::test_support::SyntheticMere;
use personae::{IdentityProvider, InMemoryProvider, PersonaId};
use retinue::identity::PrivateIdentity;
use signalman::message::{
    MessageEvent, MessageId, MessagePeer, MessageStatus, MessageTransport, QueuedReason,
    TextMessage, VoiceMessage,
};
use signalman::voice::{VoiceClip, VoiceEncoding};

use super::*;

mod radios;
mod resident;

const PERSON: [u8; 32] = [0x57; 32];
const PEER: MessagePeer = MessagePeer {
    destination: [7; 16],
    identity: Some([8; 32]),
};

fn persona(person: [u8; 32]) -> String {
    let master = InMemoryProvider::from_seed(person).master_public_key();
    PersonaId::for_master(&master.to_bytes())
        .as_uuid()
        .to_string()
}

fn account(person: [u8; 32], device: u8) -> Account {
    let station = PrivateIdentity::from_secret_bytes(&[device; 64]);
    let salt = AccountId::of(station.public()).salt();
    let provider = InMemoryProvider::from_seed(person);
    let claimed = provider.attest_derived_key(&salt).unwrap();
    Account::link(&station, claimed).unwrap()
}

fn claimed(person: [u8; 32], radio: &RadioAddress) -> RadioAccount {
    let provider = InMemoryProvider::from_seed(person);
    let word = provider.attest_derived_key(&radio.salt()).unwrap();
    RadioAccount::new(*radio, word).unwrap()
}

struct Desk {
    store: MessageStore,
    root: tempfile::TempDir,
    me: MessagePeer,
}

impl Desk {
    fn new(person: [u8; 32], device: u8) -> Self {
        Self::at(tempfile::tempdir().unwrap(), person, device)
    }

    fn at(root: tempfile::TempDir, person: [u8; 32], device: u8) -> Self {
        let store = MessageStore::open(root.path().join("device.redb"), "local").unwrap();
        let account = account(person, device);
        let me = account.peer();
        store.link(me, Ok(account)).unwrap();
        Self { store, root, me }
    }

    fn share(&self, mere: &SyntheticMere) -> Sharing {
        let mere = mere.clone();
        self.start(move || Ok((mere.clone(), persona(PERSON))))
    }

    fn start<M: RecordMere + 'static>(
        &self,
        open: impl FnMut() -> Result<(M, String), String> + Send + 'static,
    ) -> Sharing {
        self.claiming(Box::new(|radio| Ok(claimed(PERSON, radio))), open)
    }

    fn claiming<M: RecordMere + 'static>(
        &self,
        claims: Claims,
        open: impl FnMut() -> Result<(M, String), String> + Send + 'static,
    ) -> Sharing {
        let root = self.root.path().to_path_buf();
        Sharing::start(self.store.clone(), root, Arc::new(|| {}), claims, open).unwrap()
    }

    fn queue(&self, text: &str, at: u64) -> MessageId {
        self.store
            .queue_text_at(self.me, PEER, "", text, at)
            .unwrap()
    }

    fn status(&self, id: MessageId) -> Option<MessageStatus> {
        Some(self.store.book().get(id)?.status.clone())
    }
}

fn eventually(what: &str, done: impl FnMut() -> bool) {
    within(Duration::from_secs(30), what, done);
}

fn within(patience: Duration, what: &str, mut done: impl FnMut() -> bool) {
    let started = Instant::now();
    while !done() {
        assert!(started.elapsed() < patience, "never happened: {what}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn handed(id: MessageId, at: u64) -> MessageEvent {
    MessageEvent::StatusChanged {
        id,
        status: MessageStatus::HandedToRadio {
            transport_id: [9; 32],
            mode: MessageTransport::Data,
        },
        observed_unix_ms: at,
    }
}

#[test]
fn messages_and_contacts_outlive_the_device_that_wrote_them() {
    let mere = SyntheticMere::default();
    let desk = Desk::new(PERSON, 1);
    let sent = desk.queue("before Djinn opens", 100);
    let back = TextMessage::compose(PEER, desk.me, 110, "heard on the radio").unwrap();
    desk.store
        .append(MessageEvent::IncomingReceived {
            message: back.into(),
            transport_id: [3; 32],
            mode: MessageTransport::Data,
            observed_unix_ms: 111,
        })
        .unwrap();
    desk.store.save_contact(PEER, "Alice", 112).unwrap();
    let sharing = desk.share(&mere);
    eventually("the device hands its changes over", || {
        desk.store.log_len() == 0
    });
    desk.store.append(handed(sent, 120)).unwrap();
    eventually("a later status follows", || desk.store.log_len() == 0);
    drop(sharing);
    assert_eq!(desk.store.len(), 2);

    let laptop = Desk::new(PERSON, 2);
    let _sharing = laptop.share(&mere);
    eventually("the laptop shows them", || laptop.store.len() == 2);
    assert!(matches!(
        laptop.status(sent),
        Some(MessageStatus::HandedToRadio { .. })
    ));
    assert_eq!(laptop.store.contact_name(PEER), Some("Alice".into()));
    assert_eq!(laptop.store.known_local_peer(), Some(laptop.me));
}

#[test]
fn a_device_works_alone_until_its_shared_messages_open() {
    let mere = SyntheticMere::default();
    let desk = Desk::new(PERSON, 1);
    let tries = Arc::new(AtomicUsize::new(0));
    let (counted, held) = (tries.clone(), mere.clone());
    let _sharing = desk.start(move || match counted.fetch_add(1, Ordering::SeqCst) {
        0 => Err("Djinn is closed".into()),
        _ => Ok((held.clone(), persona(PERSON))),
    });
    eventually("the window is told", || {
        desk.store.standing().closed.as_deref() == Some("Djinn is closed")
    });
    let id = desk.queue("kept here", 100);
    desk.store.append(handed(id, 101)).unwrap();
    assert_eq!((desk.store.len(), desk.store.log_len()), (1, 2));
    assert!(mere.head().0.is_empty());

    assert_eq!(tries.load(Ordering::SeqCst), 1, "nobody is asked twice");
    desk.store.reopen();
    eventually("its changes are handed over", || desk.store.log_len() == 0);
    assert_eq!(desk.store.standing(), Default::default());
    assert_eq!(mere.head().of("message").count(), 1);
}

#[test]
fn a_change_handed_over_twice_is_kept_once() {
    let mere = SyntheticMere::default();
    let desk = Desk::new(PERSON, 1);
    let id = desk.queue("once", 100);
    let store = desk.store.clone();
    let mut shared = Shared::open(mere.clone(), persona(PERSON), desk.root.path(), &store).unwrap();
    let unshared = store.unshared();
    shared.exchange(&store, None).unwrap();
    let first = mere.head();
    assert_eq!(unshared.messages[0].1.message.id(), id);
    store.append(handed(id, 101)).unwrap();
    let before = store.unshared();
    shared.exchange(&store, None).unwrap();
    assert_ne!(mere.head(), first);
    let settled = mere.head();
    assert!(!before.is_empty());
    store.append(handed(id, 101)).unwrap();
    shared.exchange(&store, None).unwrap();
    assert_eq!(mere.head(), settled);
}

#[test]
fn another_persons_messages_are_neither_shared_nor_shown() {
    let mere = SyntheticMere::default();
    let desk = Desk::new([0x11; 32], 1);
    desk.queue("someone else's", 100);
    desk.store.save_contact(PEER, "Theirs", 101).unwrap();
    let _sharing = desk.share(&mere);
    eventually("the other person's store opens", || desk.store.is_empty());
    let mine = account(PERSON, 2);
    let me = mine.peer();
    desk.store.link(me, Ok(mine)).unwrap();
    desk.store.queue_text_at(me, PEER, "", "mine", 102).unwrap();
    eventually("mine is shared", || mere.head().of("message").count() == 1);
    assert_eq!(desk.store.len(), 1);
    assert_eq!(desk.store.contact_name(PEER), None);
    assert_eq!(mere.head().of("account").count(), 1);
    eventually("only theirs wait on this device", || {
        desk.store.log_len() == 2
    });
}

#[test]
fn an_unclaimed_station_keeps_its_messages_here() {
    let mere = SyntheticMere::default();
    let desk = Desk::new(PERSON, 1);
    let stranger = MessagePeer::new([5; 16], Some([6; 32]));
    desk.store
        .link(stranger, Err("the vault is locked".into()))
        .unwrap();
    let _sharing = desk.share(&mere);
    let id = desk
        .store
        .queue_text_at(stranger, PEER, "", "unclaimed", 100)
        .unwrap();
    desk.queue("claimed", 101);
    eventually("the claimed one is shared", || desk.store.log_len() == 1);
    assert_eq!(mere.head().of("message").count(), 1);
    assert!(desk.status(id).is_some());
    assert!(desk.store.standing().unclaimed.is_some());
}

#[test]
fn a_voice_clip_recorded_on_one_device_plays_on_another() {
    let mere = SyntheticMere::default();
    let desk = Desk::new(PERSON, 1);
    let clip = VoiceClip::encode_pcm(&vec![1_000; 1_440], VoiceEncoding::Lpc10).unwrap();
    let voice = VoiceMessage::compose(desk.me, PEER, 100, clip.clone()).unwrap();
    let id = voice.id;
    desk.store
        .append(MessageEvent::OutgoingQueued {
            message: voice.into(),
            reason: QueuedReason::Offline,
            observed_unix_ms: 100,
        })
        .unwrap();
    let _desk = desk.share(&mere);
    eventually("the clip is shared", || desk.store.log_len() == 0);

    let laptop = Desk::new(PERSON, 2);
    let _laptop = laptop.share(&mere);
    let held = || {
        let book = laptop.store.book();
        let clip = &book.get(id)?.message.voice()?.clip;
        clip.is_here().then(|| clip.clone())
    };
    eventually("the clip arrives", || held().is_some());
    assert_eq!(held().unwrap(), clip);
    held().unwrap().decode().unwrap();
}

#[test]
fn a_long_backlog_goes_over_in_groups() {
    let mere = SyntheticMere::default();
    let desk = Desk::new(PERSON, 1);
    for at in 1..=230 {
        desk.queue(&format!("message {at}"), at);
    }
    desk.queue(&"long ".repeat(20_000), 231);
    desk.queue("after it", 232);
    let mut shared =
        Shared::open(mere.clone(), persona(PERSON), desk.root.path(), &desk.store).unwrap();
    let mut kept = Vec::new();
    while !desk.store.unshared().is_empty() {
        shared.exchange(&desk.store, None).unwrap();
        kept.push(mere.head().of("message").count());
    }
    assert_eq!(kept, [100, 200, 230, 231, 232]);
    assert_eq!(desk.store.len(), 232);
}
