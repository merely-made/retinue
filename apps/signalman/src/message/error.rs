use super::{MessageId, MessageStatus};
use crate::voice::VoiceClipError;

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
    #[error("incoming message {0:?} cannot take an outgoing status")]
    IncomingStatusChange(MessageId),
    #[error("message {id:?} cannot move from {from:?} to {to:?}")]
    InvalidTransition {
        id: MessageId,
        from: MessageStatus,
        to: MessageStatus,
    },
}
