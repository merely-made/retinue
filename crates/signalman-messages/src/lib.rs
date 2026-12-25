#![forbid(unsafe_code)]

#[cfg(feature = "account")]
pub mod account;
mod book;
mod content;
mod error;
#[cfg(feature = "account")]
pub mod radio;
pub mod voice;

pub use book::{
    ApplyOutcome, MessageBook, MessageDirection, MessageEvent, MessageRecord, MessageStatus,
    MessageTransport, QueuedReason,
};
pub use content::{Message, MessageId, MessagePeer, TextMessage, VoiceMessage};
pub use error::MessageError;
