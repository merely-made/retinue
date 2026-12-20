#![forbid(unsafe_code)]

mod bridge;
mod dest;
mod encoding;
mod error;
pub mod proto;
mod reply;

#[cfg(feature = "tokio")]
mod control;
#[cfg(feature = "tokio")]
mod session;
#[cfg(feature = "tokio")]
mod stream;

pub use bridge::Bridge;
pub use dest::{Destination, PrivateKey, SIGNATURE_ED25519};
pub use encoding::{base32_encode, base64_decode, base64_encode};
pub use error::Error;
pub use proto::{Command, Key, LineBuf, SessionOptions};
pub use reply::Reply;
#[cfg(feature = "tokio")]
pub use session::StreamSession;
#[cfg(feature = "tokio")]
pub use stream::{Prefixed, ReadHalf, Stream, WriteHalf};

pub type Result<T> = core::result::Result<T, Error>;
