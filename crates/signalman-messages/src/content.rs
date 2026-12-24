use outrider::LxmfPayload;
use outrider::codec::prepare;
use retinue::hash::AddressHash;
use serde::{Deserialize, Serialize};

use crate::MessageError;
use crate::voice::{VoiceClip, VoiceClipFacts};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct MessageId(pub [u8; 32]);

impl MessageId {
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

fn lxmf_timestamp(authored_unix_ms: u64) -> f64 {
    authored_unix_ms as f64 / 1000.0
}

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

    pub fn kept(
        id: MessageId,
        sender: MessagePeer,
        recipient: MessagePeer,
        authored_unix_ms: u64,
        title: String,
        text: String,
    ) -> Self {
        Self {
            id,
            sender,
            recipient,
            authored_unix_ms,
            title,
            text,
            nonce: None,
        }
    }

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

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct VoiceMessage {
    pub id: MessageId,
    pub sender: MessagePeer,
    pub recipient: MessagePeer,
    pub authored_unix_ms: u64,
    pub clip: VoiceClip,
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

    pub fn kept(
        id: MessageId,
        sender: MessagePeer,
        recipient: MessagePeer,
        authored_unix_ms: u64,
        clip: VoiceClip,
    ) -> Self {
        Self {
            id,
            sender,
            recipient,
            authored_unix_ms,
            clip,
            nonce: None,
        }
    }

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

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Message {
    Text(TextMessage),
    Voice(VoiceMessage),
}

impl Message {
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

    pub fn payload(&self) -> Result<LxmfPayload, MessageError> {
        match self {
            Self::Text(message) => Ok(message.payload()),
            Self::Voice(message) => message.payload(),
        }
    }

    pub fn validate(&self, outgoing: bool) -> Result<(), MessageError> {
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
