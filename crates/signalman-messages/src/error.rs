use crate::voice::VoiceClipError;
use crate::{MessageId, MessageStatus};

#[derive(Debug, thiserror::Error)]
pub enum MessageError {
    #[error("the LXMF payload cannot be packed: {0}")]
    Lxmf(outrider::CodecError),
    #[error("the Postilion event is not a message")]
    NotMessageEvent,
    #[error(transparent)]
    Voice(#[from] VoiceClipError),
    #[error("the message identity is not the LXMF hash of its fields")]
    InvalidMessageId,
    #[error("message {0:?} has no queued or received record")]
    UnknownMessage(MessageId),
    #[error("message {0:?} conflicts with an existing object")]
    ConflictingMessage(MessageId),
    #[error("message {0:?} has a status for the other direction")]
    UnsuitableStatus(MessageId),
    #[error("incoming message {0:?} cannot take an outgoing status")]
    IncomingStatusChange(MessageId),
    #[error("message {id:?} cannot move from {from:?} to {to:?}")]
    InvalidTransition {
        id: MessageId,
        from: MessageStatus,
        to: MessageStatus,
    },
}
