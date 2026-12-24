use super::*;
use signalman::message::{QueuedReason, TextMessage, VoiceMessage};
use signalman::voice::{VoiceClip, VoiceEncoding};

#[test]
fn unknown_authenticated_sender_remains_outside_gaz_until_owner_saves_it() {
    let local = MessagePeer::new([1; 16], Some([1; 32]));
    let unknown = MessagePeer::new([2; 16], Some([2; 32]));
    let message = TextMessage::compose(unknown, local, 10, "hello").unwrap();
    let store = MessageStore::memory("local");
    store
        .append(MessageEvent::IncomingReceived {
            message: message.into(),
            transport_id: [4; 32],
            mode: signalman::message::MessageTransport::Data,
            observed_unix_ms: 11,
        })
        .unwrap();
    assert_eq!(store.len(), 1);
    assert!(store.contacts().is_empty());
    assert_eq!(store.contact_name(unknown), None);

    store.save_contact(unknown, "Alice", 12).unwrap();
    assert_eq!(store.contact_name(unknown), Some("Alice".into()));
}

#[test]
fn duplicate_event_does_not_grow_journal() {
    let message = TextMessage::compose(
        MessagePeer::new([1; 16], Some([1; 32])),
        MessagePeer::new([2; 16], None),
        10,
        "hello",
    )
    .unwrap();
    let event = MessageEvent::OutgoingQueued {
        message: message.into(),
        reason: QueuedReason::Offline,
        observed_unix_ms: 11,
    };
    let store = MessageStore::memory("local");
    assert_eq!(store.append(event.clone()).unwrap(), ApplyOutcome::Applied);
    assert_eq!(store.append(event).unwrap(), ApplyOutcome::Duplicate);
    assert_eq!(store.log_len(), 1);
}

#[test]
fn redb_reopen_replays_the_exact_journal_material() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("messages.redb");
    let message = TextMessage::compose(
        MessagePeer::new([1; 16], Some([1; 32])),
        MessagePeer::new([2; 16], None),
        10,
        "survives restart",
    )
    .unwrap();
    let id = message.id;
    {
        let first = MessageStore::open(&path, "local").unwrap();
        first
            .append(MessageEvent::OutgoingQueued {
                message: message.into(),
                reason: QueuedReason::Offline,
                observed_unix_ms: 11,
            })
            .unwrap();
    }
    let reopened = MessageStore::open(&path, "local").unwrap();
    let record = reopened.records().next().unwrap();
    assert_eq!(record.message.id(), id);
    assert_eq!(record.message.text(), Some("survives restart"));
    assert_eq!(record.status.label(), "offline, queued");
    assert_eq!(reopened.log_len(), 1);
}

#[test]
fn voice_reopens_from_the_same_journal_as_text() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("voice.redb");
    let clip = VoiceClip::encode_pcm(&vec![1_000_i16; 1_440], VoiceEncoding::Lpc10).unwrap();
    let message = VoiceMessage::compose(
        MessagePeer::new([1; 16], Some([1; 32])),
        MessagePeer::new([2; 16], None),
        10,
        clip.clone(),
    )
    .unwrap();
    let id = message.id;
    {
        let first = MessageStore::open(&path, "local").unwrap();
        first
            .append(MessageEvent::OutgoingQueued {
                message: message.into(),
                reason: QueuedReason::Offline,
                observed_unix_ms: 11,
            })
            .unwrap();
    }

    let reopened = MessageStore::open(&path, "local").unwrap();
    let record = reopened.records().next().unwrap();
    let voice = record.message.voice().unwrap();
    assert_eq!(record.message.id(), id);
    assert_eq!(voice.clip, clip);
    assert_eq!(voice.facts().duration_ms, 180);
    assert_eq!(reopened.log_len(), 1);
}
