use outrider::LxmfPayload;
use postilion::Event;
use retinue::endpoint::PayloadMode;

use super::*;
use crate::voice::VoiceClip;

fn peer(byte: u8) -> MessagePeer {
    MessagePeer::new([byte; 16], Some([byte; 32]))
}

#[test]
fn restart_replay_is_exact_and_duplicate_receive_is_idempotent() {
    let message = TextMessage::compose(peer(1), peer(2), 100, "hello").unwrap();
    let events = vec![
        MessageEvent::OutgoingQueued {
            message: message.clone().into(),
            reason: QueuedReason::Offline,
            observed_unix_ms: 101,
        },
        MessageEvent::StatusChanged {
            id: message.id,
            status: MessageStatus::HandedToRadio {
                transport_id: [9; 32],
                mode: MessageTransport::Data,
            },
            observed_unix_ms: 102,
        },
    ];
    let first = MessageBook::replay(&events).unwrap();
    let second = MessageBook::replay(&events).unwrap();
    assert_eq!(first, second);

    let incoming = TextMessage::compose(peer(2), peer(1), 103, "back").unwrap();
    let duplicate = MessageEvent::IncomingReceived {
        message: incoming.into(),
        transport_id: [8; 32],
        mode: MessageTransport::Resource,
        observed_unix_ms: 104,
    };
    let mut book = first;
    assert_eq!(book.apply(&duplicate).unwrap(), ApplyOutcome::Applied);
    assert_eq!(book.apply(&duplicate).unwrap(), ApplyOutcome::Duplicate);
    assert_eq!(book.len(), 2);
    assert_eq!(
        book.iter()
            .filter_map(|record| record.message.text())
            .collect::<Vec<_>>(),
        vec!["hello", "back"]
    );
}

#[test]
fn status_words_keep_transport_facts_distinct() {
    assert_eq!(
        MessageStatus::Queued(QueuedReason::ReadyForCarriage).label(),
        "queued for station"
    );
    assert_ne!(
        MessageStatus::Queued(QueuedReason::Offline).label(),
        MessageStatus::HandedToRadio {
            transport_id: [0; 32],
            mode: MessageTransport::Data,
        }
        .label()
    );
    assert_ne!(
        MessageStatus::AcceptedByPropagationNode.label(),
        MessageStatus::FetchedFromPropagationNode {
            transport_id: [1; 32],
            mode: MessageTransport::Resource,
        }
        .label()
    );
    assert_eq!(
        MessageStatus::Failed("radio closed".into()).label(),
        "failed"
    );
}

fn stock_event(remote: MessagePeer, payload: LxmfPayload) -> Event {
    Event::Message {
        message_id: [8; 32],
        from: remote.address(),
        sender_identity: remote.identity.unwrap(),
        mode: PayloadMode::Data,
        payload,
    }
}

#[test]
fn a_stock_text_message_is_read_as_its_title_and_content() {
    let (local, remote) = (peer(1), peer(2));
    let event = stock_event(
        remote,
        LxmfPayload::text(1_700_000_000.25, "Hi", "plain words from Sideband"),
    );
    let observed = incoming_event(&event, local, 110).unwrap();
    let MessageEvent::IncomingReceived {
        message: Message::Text(text),
        ..
    } = &observed
    else {
        panic!("a stock message is text: {observed:?}");
    };
    assert_eq!(
        text.id,
        MessageId([8; 32]),
        "the id is the proven LXMF hash"
    );
    assert_eq!(text.sender, remote);
    assert_eq!(text.recipient, local);
    assert_eq!(text.title, "Hi");
    assert_eq!(text.text, "plain words from Sideband");
    assert_eq!(text.authored_unix_ms, 1_700_000_000_250);
    let mut book = MessageBook::default();
    assert_eq!(book.apply(&observed).unwrap(), ApplyOutcome::Applied);
    assert_eq!(book.apply(&observed).unwrap(), ApplyOutcome::Duplicate);
}

#[test]
fn stock_audio_in_a_codec_signalman_lacks_is_still_read_as_text() {
    let mut payload = LxmfPayload::text(1.0, "", "caption");
    payload.fields = rmpv::Value::Map(vec![(
        rmpv::Value::from(outrider::fields::AUDIO),
        rmpv::Value::Array(vec![
            rmpv::Value::from(outrider::fields::audio::CODEC2_1200),
            rmpv::Value::Binary(vec![1, 2, 3]),
        ]),
    )]);
    let observed = incoming_event(&stock_event(peer(2), payload), peer(1), 110).unwrap();
    assert_eq!(
        MessageBook::replay([&observed])
            .unwrap()
            .iter()
            .next()
            .unwrap()
            .message
            .text(),
        Some("caption")
    );
}

#[test]
fn an_outgoing_id_is_the_lxmf_hash_of_its_plain_payload() {
    let message = TextMessage::compose(peer(1), peer(2), 1_500, "hello").unwrap();
    let payload = Message::from(message.clone()).payload().unwrap();
    assert_eq!(payload.timestamp, 1.5);
    assert!(payload.title.is_empty());
    assert_eq!(payload.content, b"hello");
    let prepared = outrider::codec::prepare([2; 16], [1; 16], &payload).unwrap();
    assert_eq!(message.id, MessageId(prepared.message_id));

    let mut tampered = message;
    tampered.text = "changed".into();
    assert!(matches!(
        MessageBook::default().apply(&MessageEvent::OutgoingQueued {
            message: tampered.into(),
            reason: QueuedReason::Offline,
            observed_unix_ms: 1,
        }),
        Err(MessageError::InvalidMessageId)
    ));
}

#[test]
fn voice_rides_the_audio_field_with_an_empty_body() {
    let clip =
        VoiceClip::encode_pcm(&vec![1_000_i16; 1_440], crate::voice::VoiceEncoding::Lpc10).unwrap();
    let voice: Message = VoiceMessage::compose(peer(1), peer(2), 100, clip.clone())
        .unwrap()
        .into();
    let payload = voice.payload().unwrap();
    assert!(payload.title.is_empty() && payload.content.is_empty());
    let received = Message::received(peer(1), peer(2), voice.id().0, &payload);
    assert_eq!(received.voice().unwrap().clip, clip);
    assert_eq!(received, voice);
}

#[test]
fn records_written_before_plain_lxmf_still_replay() {
    // An outgoing text and voice record as the envelope format wrote them.
    let clip =
        VoiceClip::encode_pcm(&vec![1_000_i16; 1_440], crate::voice::VoiceEncoding::Lpc10).unwrap();
    let bytes = |n: u8, len: usize| vec![n; len];
    let peer_json =
        |n: u8| serde_json::json!({"destination": bytes(n, 16), "identity": bytes(n, 32)});
    let text = serde_json::json!({"OutgoingQueued": {
        "message": {"id": bytes(5, 32), "sender": peer_json(1), "recipient": peer_json(2),
            "authored_unix_ms": 100, "nonce": bytes(3, 32), "text": "old"},
        "reason": "Offline", "observed_unix_ms": 101}});
    let voice = serde_json::json!({"OutgoingQueued": {
        "message": {"id": bytes(6, 32), "sender": peer_json(1), "recipient": peer_json(2),
            "authored_unix_ms": 100, "nonce": bytes(4, 32), "clip_hash": bytes(7, 32),
            "clip": serde_json::to_value(&clip).unwrap()},
        "reason": "Offline", "observed_unix_ms": 102}});
    let events: Vec<MessageEvent> = [text, voice]
        .into_iter()
        .map(|value| serde_json::from_value(value).unwrap())
        .collect();
    let book = MessageBook::replay(&events).unwrap();
    assert_eq!(
        book.get(MessageId([5; 32])).unwrap().message.text(),
        Some("old")
    );
    let old_voice = &book.get(MessageId([6; 32])).unwrap().message;
    assert_eq!(old_voice.voice().unwrap().clip, clip);
    // A kept record is sent as plain LXMF too.
    assert_eq!(old_voice.payload().unwrap().content, b"");
    let reserialized = serde_json::to_string(&events[0]).unwrap();
    assert!(reserialized.contains("\"nonce\""));
}

#[test]
fn text_and_voice_share_one_replayable_log_without_retagging_text() {
    let text = TextMessage::compose(peer(1), peer(2), 100, "hello").unwrap();
    let text_event = MessageEvent::OutgoingQueued {
        message: text.into(),
        reason: QueuedReason::Offline,
        observed_unix_ms: 101,
    };
    let text_json = serde_json::to_string(&text_event).unwrap();
    assert!(text_json.contains("\"text\":\"hello\""));
    assert!(!text_json.contains("\"Text\""));

    let clip =
        VoiceClip::encode_pcm(&vec![1_000_i16; 1_440], crate::voice::VoiceEncoding::Lpc10).unwrap();
    let voice = VoiceMessage::compose(peer(1), peer(2), 102, clip).unwrap();
    let voice_id = voice.id;
    let voice_event = MessageEvent::OutgoingQueued {
        message: voice.into(),
        reason: QueuedReason::Offline,
        observed_unix_ms: 103,
    };
    let persisted = serde_json::to_vec(&voice_event).unwrap();
    let restored: MessageEvent = serde_json::from_slice(&persisted).unwrap();
    let book = MessageBook::replay([&text_event, &restored]).unwrap();

    assert_eq!(book.len(), 2);
    assert!(book.get(voice_id).unwrap().message.voice().is_some());
}
