//! Authored text and voice messages, their identities, and their LXMF forms.
//!
//! A message is plain LXMF, as stock clients write it: the content carries the
//! text, the title is free text and empty unless the author gives one, and a
//! voice clip rides LXMF's audio field. A message's identity is its LXMF
//! message hash, SHA-256 over destination, source, and the packed timestamp,
//! title, content and fields. An outgoing message knows it before carriage and
//! a received one keeps the hash its sender signed. LXMF's signature carries
//! sender authority, so the body repeats none of it.

use outrider::LxmfPayload;
use outrider::codec::prepare;
use retinue::hash::AddressHash;
use serde::{Deserialize, Serialize};

use super::MessageError;
use crate::voice::{VoiceClip, VoiceClipFacts};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct MessageId(pub [u8; 32]);

impl MessageId {
    /// The LXMF message hash of `payload` sent from `sender` to `recipient`.
    pub fn of_payload(
        sender: MessagePeer,
        recipient: MessagePeer,
        payload: &LxmfPayload,
    ) -> Result<Self, MessageError> {
        prepare(recipient.destination, sender.destination, payload)
            .map(|prepared| Self(prepared.message_id))
            .map_err(MessageError::Lxmf)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MessagePeer {
    pub destination: [u8; 16],
    /// A proven Ed25519 key when one is known. Its presence makes a sender
    /// addressable; it does not make that sender a saved contact.
    pub identity: Option<[u8; 32]>,
}

impl MessagePeer {
    pub fn new(destination: [u8; 16], identity: Option<[u8; 32]>) -> Self {
        Self {
            destination,
            identity,
        }
    }

    pub fn address(self) -> AddressHash {
        AddressHash::from_bytes(self.destination)
    }
}

impl From<AddressHash> for MessagePeer {
    fn from(value: AddressHash) -> Self {
        Self::new(*value.as_bytes(), None)
    }
}

/// LXMF timestamps are seconds as a float. An outgoing one is derived from the
/// authored millisecond so the same record always packs to the same hash.
fn lxmf_timestamp(authored_unix_ms: u64) -> f64 {
    authored_unix_ms as f64 / 1000.0
}

/// A received timestamp in milliseconds, for display and ordering only. `as`
/// saturates, so a hostile value lands at zero or the maximum.
fn authored_unix_ms(timestamp: f64) -> u64 {
    (timestamp * 1000.0).round() as u64
}

fn text_of(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TextMessage {
    pub id: MessageId,
    pub sender: MessagePeer,
    pub recipient: MessagePeer,
    pub authored_unix_ms: u64,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub title: String,
    pub text: String,
    /// Present only on records written before Signalman sent plain LXMF. Their
    /// id is the old envelope hash and is kept as written.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    nonce: Option<[u8; 32]>,
}

impl TextMessage {
    pub fn compose(
        sender: MessagePeer,
        recipient: MessagePeer,
        authored_unix_ms: u64,
        text: impl Into<String>,
    ) -> Result<Self, MessageError> {
        Self::compose_titled(sender, recipient, authored_unix_ms, String::new(), text)
    }

    pub fn compose_titled(
        sender: MessagePeer,
        recipient: MessagePeer,
        authored_unix_ms: u64,
        title: impl Into<String>,
        text: impl Into<String>,
    ) -> Result<Self, MessageError> {
        let mut message = Self {
            id: MessageId([0; 32]),
            sender,
            recipient,
            authored_unix_ms,
            title: title.into(),
            text: text.into(),
            nonce: None,
        };
        message.id = MessageId::of_payload(sender, recipient, &message.payload())?;
        Ok(message)
    }

    /// A received LXMF message as text. `id` is the hash the transport proved.
    pub fn received(
        sender: MessagePeer,
        recipient: MessagePeer,
        id: [u8; 32],
        payload: &LxmfPayload,
    ) -> Self {
        Self {
            id: MessageId(id),
            sender,
            recipient,
            authored_unix_ms: authored_unix_ms(payload.timestamp),
            title: text_of(&payload.title),
            text: text_of(&payload.content),
            nonce: None,
        }
    }

    pub fn payload(&self) -> LxmfPayload {
        LxmfPayload::text(
            lxmf_timestamp(self.authored_unix_ms),
            self.title.as_bytes(),
            self.text.as_bytes(),
        )
    }

    fn validate_outgoing(&self) -> Result<(), MessageError> {
        if self.nonce.is_some() {
            return Ok(());
        }
        if MessageId::of_payload(self.sender, self.recipient, &self.payload())? != self.id {
            return Err(MessageError::InvalidMessageId);
        }
        Ok(())
    }
}

/// A Pipit clip carried in LXMF's audio field under the custom-codec mode.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct VoiceMessage {
    pub id: MessageId,
    pub sender: MessagePeer,
    pub recipient: MessagePeer,
    pub authored_unix_ms: u64,
    pub clip: VoiceClip,
    /// Present only on records written before Signalman sent plain LXMF.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    nonce: Option<[u8; 32]>,
}

impl VoiceMessage {
    pub fn compose(
        sender: MessagePeer,
        recipient: MessagePeer,
        authored_unix_ms: u64,
        clip: VoiceClip,
    ) -> Result<Self, MessageError> {
        let mut message = Self {
            id: MessageId([0; 32]),
            sender,
            recipient,
            authored_unix_ms,
            clip,
            nonce: None,
        };
        message.id = MessageId::of_payload(sender, recipient, &message.payload()?)?;
        Ok(message)
    }

    /// A received LXMF message whose audio field holds a Pipit clip.
    pub fn received(
        sender: MessagePeer,
        recipient: MessagePeer,
        id: [u8; 32],
        payload: &LxmfPayload,
    ) -> Result<Self, MessageError> {
        Ok(Self {
            id: MessageId(id),
            sender,
            recipient,
            authored_unix_ms: authored_unix_ms(payload.timestamp),
            clip: VoiceClip::from_payload(payload)?,
            nonce: None,
        })
    }

    /// One LXMF payload with an empty title and content; the clip bytes live
    /// only in audio field 7.
    pub fn payload(&self) -> Result<LxmfPayload, MessageError> {
        let mut payload = LxmfPayload::text(
            lxmf_timestamp(self.authored_unix_ms),
            Vec::new(),
            Vec::new(),
        );
        self.clip.attach(&mut payload)?;
        Ok(payload)
    }

    pub fn facts(&self) -> VoiceClipFacts {
        self.clip.facts()
    }

    fn validate(&self, outgoing: bool) -> Result<(), MessageError> {
        self.clip.validate()?;
        if outgoing
            && self.nonce.is_none()
            && MessageId::of_payload(self.sender, self.recipient, &self.payload()?)? != self.id
        {
            return Err(MessageError::InvalidMessageId);
        }
        Ok(())
    }
}

/// Text and voice share one event log. Untagged, so text records keep the
/// shape they were first written in.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Message {
    Text(TextMessage),
    Voice(VoiceMessage),
}

impl Message {
    /// Read any authenticated LXMF message. A Pipit clip in the audio field
    /// makes it voice; everything else, stock audio codecs included, is read
    /// as its title and content.
    pub fn received(
        sender: MessagePeer,
        recipient: MessagePeer,
        id: [u8; 32],
        payload: &LxmfPayload,
    ) -> Self {
        match VoiceMessage::received(sender, recipient, id, payload) {
            Ok(voice) => voice.into(),
            Err(_) => TextMessage::received(sender, recipient, id, payload).into(),
        }
    }

    pub fn id(&self) -> MessageId {
        match self {
            Self::Text(message) => message.id,
            Self::Voice(message) => message.id,
        }
    }

    pub fn sender(&self) -> MessagePeer {
        match self {
            Self::Text(message) => message.sender,
            Self::Voice(message) => message.sender,
        }
    }

    pub fn recipient(&self) -> MessagePeer {
        match self {
            Self::Text(message) => message.recipient,
            Self::Voice(message) => message.recipient,
        }
    }

    pub fn text(&self) -> Option<&str> {
        match self {
            Self::Text(message) => Some(&message.text),
            Self::Voice(_) => None,
        }
    }

    pub fn voice(&self) -> Option<&VoiceMessage> {
        match self {
            Self::Text(_) => None,
            Self::Voice(message) => Some(message),
        }
    }

    /// The LXMF payload for the station boundary. Its hash is this message's
    /// id, except on records kept from before plain LXMF.
    pub fn payload(&self) -> Result<LxmfPayload, MessageError> {
        match self {
            Self::Text(message) => Ok(message.payload()),
            Self::Voice(message) => message.payload(),
        }
    }

    /// An outgoing record must hash to its id; a received one keeps the id its
    /// transport proved.
    pub(super) fn validate(&self, outgoing: bool) -> Result<(), MessageError> {
        match self {
            Self::Text(message) if outgoing => message.validate_outgoing(),
            Self::Text(_) => Ok(()),
            Self::Voice(message) => message.validate(outgoing),
        }
    }
}

impl From<TextMessage> for Message {
    fn from(value: TextMessage) -> Self {
        Self::Text(value)
    }
}

impl From<VoiceMessage> for Message {
    fn from(value: VoiceMessage) -> Self {
        Self::Voice(value)
    }
}
