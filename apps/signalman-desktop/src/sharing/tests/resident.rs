use std::process::Command;

use domain_store::{Embedded, SESSION};
use dramatis_resident::custody_host::ResidentCustody;
use eidetic::pack::{PackHeader, Part, SignedPack, WASM_COMPONENT};
use mere_records::keyed::{Merging, Records, Sides};
use mere_resident::authority_guest::{AuthorityReview, GuestStore, POWER};
use mere_resident::embedded_reservoir::{ReservoirAttachment, ReservoirAttachmentOptions};
use mere_resident::pairing::{PairOutcome, pair_device_with_prekey, pairing_facts};
use mere_resident::personal_sync::personal_graph_id;
use mere_resident::settings::{default_app_dir, settings_path};
use mere_resident::sync::listed_device::ListedCustody;
use mere_resident::test_custody;
use ostiary::app_admission::AppId;
use personae::{Ed25519Keypair, ProfileId};

use super::*;

const ROOT: &str = "SIGNALMAN_SHARED_TEST_ROOT";
const GRAPH: &str = "conversations-test";
const GUEST: &str = "signalman-conversations-authority";
const KEYED: Duration = Duration::from_secs(20);
const PATIENCE: Duration = Duration::from_secs(120);

fn component() -> Vec<u8> {
    let guest = Path::new(env!("CARGO_MANIFEST_DIR")).join("../signalman-records/authority-guest");
    let mut cargo = Command::new("cargo");
    cargo
        .current_dir(&guest)
        .args(["build", "--release", "--target", "wasm32-wasip2"]);
    for (key, _) in std::env::vars() {
        let kept = ["CARGO_HOME", "CARGO_BUILD_JOBS"].contains(&key.as_str());
        let set = ["CARGO", "RUSTC", "RUSTUP", "RUSTFLAGS", "RUSTDOCFLAGS"];
        if !kept && set.iter().any(|prefix| key.starts_with(prefix)) {
            cargo.env_remove(key);
        }
    }
    let target = guest.join("target");
    cargo.env("CARGO_TARGET_DIR", &target);
    assert!(cargo.status().unwrap().success(), "the guest did not build");
    let built = "wasm32-wasip2/release/signalman_authority_guest.wasm";
    std::fs::read(target.join(built)).unwrap()
}

fn install(shared_root: &Path, persona: PersonaId) {
    let component = component();
    let author = InMemoryProvider::from_seed([0x58; 32]);
    let id = format!("https://example.test/packs/{GUEST}");
    let mut header = PackHeader::participant(&id, "1.0.0", "MPL-2.0", GUEST);
    header.scopes = vec![POWER.into()];
    header.parts = vec![Part::of(
        &format!("{GUEST}.wasm"),
        WASM_COMPONENT,
        "application/wasm",
        &component,
    )];
    let pack = SignedPack::seal(&header, author.master_keypair()).unwrap();
    let hash = SignedPack::open(&pack).unwrap().address.to_hex();
    let review = AuthorityReview::prepare(&pack, &hash, &component).unwrap();
    assert_eq!(review.domain, DOMAIN);
    let store = GuestStore::at(shared_root, persona);
    review
        .approve(&store, AppId::new(SIGNALMAN_APP), false)
        .unwrap();
}

/// One of a person's computers. Both share this process's app folder, and with it one cache of
/// fetched clips, which only one of them can have open at a time.
struct Machine {
    name: &'static str,
    resident: Resident,
    persona: PersonaId,
    desk: Desk,
    running: Option<(Sharing, Embedded)>,
}

impl Machine {
    fn new(root: &Path, name: &'static str, device: u8) -> Self {
        let own = root.join(format!("{name}-{}", std::process::id()));
        let label = own.file_name().unwrap().to_string_lossy();
        let resident = Resident {
            endpoint: if cfg!(windows) {
                format!(r"\\.\pipe\signalman-{label}")
            } else {
                format!("/tmp/signalman-{label}.sock")
            },
            shared_root: own.join("shared"),
            vault_dir: own.join("vault"),
        };
        std::fs::create_dir_all(&resident.shared_root).unwrap();
        let persona = test_custody::start_wallet(&resident.shared_root, PERSON, name).unwrap();
        install(&resident.shared_root, persona);
        let settings = settings_path(&default_app_dir(), &ProfileId(name.into()));
        std::fs::create_dir_all(settings.parent().unwrap()).unwrap();
        let written = serde_json::json!({
            "device_label": name,
            "content": { "root": own.join("content") },
            "sync": {
                "graph": GRAPH,
                "store_path": own.join("personal.redb"),
                "encrypted": name == "desk",
            },
        });
        std::fs::write(settings, written.to_string()).unwrap();
        let kept = tempfile::tempdir_in(&own).unwrap();
        Self {
            name,
            resident,
            persona,
            desk: Desk::at(kept, PERSON, device),
            running: None,
        }
    }

    fn custody(&self) -> Arc<dyn ResidentCustody> {
        let custody = test_custody::in_memory(self.name, "Synthetic reader", PERSON);
        custody.name_device(Some(self.name.into()));
        custody
    }

    fn enroll(&self, second: &Self) {
        let held = [self, second].map(|machine| (machine.custody(), &machine.resident.shared_root));
        let devices = [0, 1].map(|n| (&held[n].0, held[n].1.as_path()));
        let master = Ed25519Keypair::from_seed(PERSON);
        test_custody::enroll_second(&master, devices, personal_graph_id(GRAPH)).unwrap();
    }

    fn pair(&self, other: &Self) {
        let listed = ListedCustody {
            custody: other.custody(),
            wallet: other.resident.shared_root.clone(),
        };
        let app = default_app_dir();
        let theirs = ProfileId(other.name.into());
        let facts = pairing_facts(&listed, &app, &theirs, Some(&app.join("data")))
            .unwrap()
            .unwrap();
        let paired = pair_device_with_prekey(
            &app,
            &ProfileId(self.name.into()),
            facts.node_id,
            Some(facts.root),
            other.name,
            1,
            Some(facts.prekey),
        );
        assert!(matches!(paired.unwrap(), PairOutcome::Added { .. }));
    }

    fn embed(&self) -> Embedded {
        let custody = test_custody::in_memory(self.name, "Synthetic reader", PERSON);
        let options = ReservoirAttachmentOptions {
            endpoint: self.resident.endpoint.clone(),
            application: AppId::new(SIGNALMAN_APP),
            declaration: used(None).declaration,
            grants: Vec::new(),
            shared_root: self.resident.shared_root.clone(),
            persona: self.persona,
            domain: catchment::DomainId::new(DOMAIN).unwrap(),
            session_duration: SESSION,
        };
        Embedded::hold(SIGNALMAN_APP, async move || {
            ReservoirAttachment::open(options, || async { Ok(custody) })
                .await
                .map_err(|error| error.to_string())
        })
        .unwrap()
    }

    fn start(&mut self) {
        let embedded = self.embed();
        let endpoint = self.resident.endpoint.clone();
        let sharing = self.desk.start(move || {
            let mere = Attached::open(&used(None), endpoint.clone(), None, None)?;
            let persona = mere.persona().to_owned();
            Ok((mere, persona))
        });
        self.running = Some((sharing, embedded));
        within(Duration::from_secs(3_000), "its conversations open", || {
            self.desk.store.standing() == Default::default()
        });
    }

    fn stop(&mut self) {
        let (sharing, embedded) = self.running.take().unwrap();
        drop(sharing);
        drop(embedded);
    }
}

#[derive(Clone)]
struct Careless;

impl Merging for Careless {
    fn validate(&self, _: &Records) -> Result<(), String> {
        Ok(())
    }

    fn both_changed(&self, _: &str, _: Sides<'_>) -> Option<Option<Value>> {
        None
    }
}

fn djinn_refuses_a_message_without_its_account(machine: &Machine) {
    let checked = used(None);
    let unchecked = DomainUse {
        app: checked.app,
        declaration: checked.declaration,
        domain: checked.domain,
        title: checked.title,
        vocabulary: checked.vocabulary,
        rules: Careless,
    };
    let endpoint = machine.resident.endpoint.clone();
    let mere = Attached::open(&unchecked, endpoint, None, None).unwrap();
    let kept = Kept::open(mere, Careless, None).unwrap();
    let stranger = Desk::new([0x11; 32], 9);
    stranger.queue("not this person's", 1);
    let book = stranger.store.book();
    let refused = kept.save(|records| {
        book.iter()
            .try_for_each(|record| put_message(records, record).map(drop))
    });
    let refused = refused.err().unwrap();
    assert!(refused.contains("the resident refused"), "{refused}");
}

#[test]
fn messages_follow_a_person_between_two_devices() {
    let root = tempfile::tempdir().unwrap();
    let child = "sharing::tests::resident::two_devices_child";
    let output = Command::new(std::env::current_exe().unwrap())
        .args(["--ignored", "--exact", "--nocapture", child])
        .env(ROOT, root.path())
        .env("LOCALAPPDATA", root.path().join("settings"))
        .env("XDG_DATA_HOME", root.path().join("settings"))
        .output()
        .unwrap();
    let said = [output.stdout, output.stderr].concat();
    let said = String::from_utf8_lossy(&said);
    assert!(output.status.success(), "{said}");
    assert!(said.contains("1 passed"), "{said}");
}

#[test]
#[ignore = "launched in its own process with its own directories by the test above"]
fn two_devices_child() {
    let root = PathBuf::from(std::env::var_os(ROOT).expect("the parent's directory"));
    let mut desk = Machine::new(&root, "desk", 1);
    let mut laptop = Machine::new(&root, "laptop", 2);
    let older = desk.desk.root.path().join("messages.redb");
    std::fs::write(&older, b"an older history").unwrap();
    desk.enroll(&laptop);
    desk.start();
    let sent = desk.desk.queue("from the desk", 100);
    desk.desk.store.save_contact(PEER, "Alice", 101).unwrap();
    eventually("the desk's are kept", || desk.desk.store.log_len() == 0);
    djinn_refuses_a_message_without_its_account(&desk);

    desk.stop();
    desk.start();
    assert_eq!(desk.desk.store.len(), 1, "they survive a restart");

    desk.pair(&laptop);
    laptop.pair(&desk);
    laptop.start();
    std::thread::sleep(KEYED);
    laptop.stop();
    laptop.start();
    within(PATIENCE, "the message reaches the laptop", || {
        laptop.desk.status(sent).is_some()
    });
    assert_eq!(laptop.desk.store.contact_name(PEER), Some("Alice".into()));

    laptop.stop();
    let away = laptop.desk.queue("from the train", 200);
    let clip = VoiceClip::encode_pcm(&[1_000; 1_440], VoiceEncoding::Lpc10).unwrap();
    let voice = VoiceMessage::compose(desk.desk.me, PEER, 201, clip.clone()).unwrap();
    let spoken = voice.id;
    desk.desk
        .store
        .append(MessageEvent::OutgoingQueued {
            message: voice.into(),
            reason: QueuedReason::Offline,
            observed_unix_ms: 201,
        })
        .unwrap();
    desk.desk.store.append(handed(sent, 202)).unwrap();
    eventually("the desk's are kept", || desk.desk.store.log_len() == 0);
    desk.stop();
    desk.start();
    laptop.start();
    within(PATIENCE, "both end the same", || {
        desk.desk.store.book() == laptop.desk.store.book() && laptop.desk.store.len() == 3
    });
    assert!(desk.desk.status(away).is_some());
    let book = laptop.desk.store.book();
    assert_eq!(
        book.get(spoken).unwrap().message.voice().unwrap().clip,
        clip
    );
    assert!(matches!(
        laptop.desk.status(sent),
        Some(MessageStatus::HandedToRadio { .. })
    ));
    assert_eq!(desk.desk.store.contacts(), laptop.desk.store.contacts());
    assert_eq!(std::fs::read(&older).unwrap(), b"an older history");
}

/// Times a long history against a real resident. `SIGNALMAN_SHARED_TEST_ROOT` names an empty
/// folder and `SIGNALMAN_SHARED_TEST_MESSAGES` how many messages to keep.
#[test]
#[ignore = "a measurement, run by hand with its own directories"]
fn a_long_history_is_timed() {
    let root = PathBuf::from(std::env::var_os(ROOT).expect("an empty folder"));
    let many = std::env::var("SIGNALMAN_SHARED_TEST_MESSAGES").unwrap();
    let many: u64 = many.parse().unwrap();
    let timed =
        |what: &str, since: Instant| eprintln!("{many} messages, {what}: {:?}", since.elapsed());
    let mut desk = Machine::new(&root, "desk", 1);
    desk.start();
    let since = Instant::now();
    for at in 0..many {
        desk.desk.queue(
            &format!("message {at}, about as long as people write"),
            at + 1,
        );
    }
    timed("queued", since);
    within(Duration::from_secs(20_000), "they are kept", || {
        assert_eq!(desk.desk.store.standing().trouble, None);
        desk.desk.store.log_len() == 0
    });
    timed("queued and kept", since);
    for at in 0..3 {
        let since = Instant::now();
        desk.desk.queue("one more", many + at + 1);
        timed("one more shown", since);
        within(PATIENCE, "it is kept", || desk.desk.store.log_len() == 0);
        timed("one more kept", since);
    }
    desk.stop();
    let since = Instant::now();
    desk.start();
    timed("opened again", since);
    let book = desk.desk.store.len() as u64;
    assert_eq!(book, many + 3);
}
