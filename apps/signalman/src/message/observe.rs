//! Station events and send results reduced to message events.

use outrider::LxmfPayload;
use postilion::{Event, Sent};
use retinue::endpoint::PayloadMode;

use super::{
    Message, MessageError, MessageEvent, MessageId, MessagePeer, MessageStatus, QueuedReason,
};

/// A station event reduced to Signalman's correspondence vocabulary.
///
/// Peer discovery remains a radio fact rather than a message, and a refused
/// frame remains visible without manufacturing a conversation record.
// Incoming carries the full message event inline: observations are handed straight to the
// store and the face, and a per-message Box buys nothing at this rate.
#[allow(clippy::large_enum_variant)]
#[derive(Clone, Debug)]
pub enum MessageObservation {
    Incoming(MessageEvent),
    PeerAppeared {
        destination: MessagePeer,
        name: Option<String>,
    },
    Dropped(String),
}

pub fn observe_station_event(
    event: &Event,
    local: MessagePeer,
    observed_unix_ms: u64,
) -> Result<MessageObservation, MessageError> {
    match event {
        Event::Message { .. } => {
            incoming_event(event, local, observed_unix_ms).map(MessageObservation::Incoming)
        }
        Event::PeerAppeared(peer) => Ok(MessageObservation::PeerAppeared {
            destination: peer.destination.into(),
            name: peer.name.clone(),
        }),
        Event::Dropped(message) => Ok(MessageObservation::Dropped(message.clone())),
    }
}

/// Convert an authenticated Postilion receive event into a replay event.
///
/// Postilion has already checked the LXMF signature against the sender's
/// announced identity, so any stock message is accepted as it stands.
pub fn incoming_event(
    event: &Event,
    local: MessagePeer,
    observed_unix_ms: u64,
) -> Result<MessageEvent, MessageError> {
    let Event::Message {
        message_id,
        from,
        sender_identity,
        mode,
        payload,
    } = event
    else {
        return Err(MessageError::NotMessageEvent);
    };
    let sender = MessagePeer::new(*from.as_bytes(), Some(*sender_identity));
    Ok(incoming_payload_event(
        payload,
        sender,
        local,
        *message_id,
        *mode,
        observed_unix_ms,
    ))
}

/// A direct receive fact for a payload whose sender and message hash the
/// caller's transport proved.
pub fn incoming_payload_event(
    payload: &LxmfPayload,
    authenticated_sender: MessagePeer,
    local: MessagePeer,
    transport_id: [u8; 32],
    mode: PayloadMode,
    observed_unix_ms: u64,
) -> MessageEvent {
    MessageEvent::IncomingReceived {
        message: Message::received(authenticated_sender, local, transport_id, payload),
        transport_id,
        mode: mode.into(),
        observed_unix_ms,
    }
}

/// The same authenticated payload after a propagation fetch. This keeps the
/// visible receipt distinct from direct delivery.
pub fn fetched_payload_event(
    payload: &LxmfPayload,
    authenticated_sender: MessagePeer,
    local: MessagePeer,
    transport_id: [u8; 32],
    mode: PayloadMode,
    observed_unix_ms: u64,
) -> MessageEvent {
    MessageEvent::IncomingFetched {
        message: Message::received(authenticated_sender, local, transport_id, payload),
        transport_id,
        mode: mode.into(),
        observed_unix_ms,
    }
}

pub fn sent_event(id: MessageId, sent: &Sent, observed_unix_ms: u64) -> MessageEvent {
    let status = match sent {
        Sent::HandedToRadio { message_id, mode } => MessageStatus::HandedToRadio {
            transport_id: *message_id,
            mode: (*mode).into(),
        },
        Sent::NoSuchPeer => MessageStatus::Queued(QueuedReason::WaitingForPeer),
    };
    MessageEvent::StatusChanged {
        id,
        status,
        observed_unix_ms,
    }
}
