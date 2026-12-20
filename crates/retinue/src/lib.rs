#![cfg_attr(doctest, doc = include_str!("../tests/doctests.md"))]
#![forbid(unsafe_code)]

#![no_std]

#[cfg(feature = "alloc")]
extern crate alloc;
#[cfg(any(feature = "tokio", feature = "compression", test))]
extern crate std;

#[cfg(feature = "alloc")]
pub mod address_book;
#[cfg(feature = "alloc")]
pub mod announce;
#[cfg(feature = "tokio")]
pub mod announce_admission;
#[cfg(feature = "alloc")]
pub mod announce_freshness;
#[cfg(feature = "alloc")]
pub mod artifact;
pub mod auto;
pub mod capacity;
#[cfg(feature = "alloc")]
pub mod channel;
pub mod command;
#[cfg(feature = "alloc")]
pub mod destination;
#[cfg(feature = "tokio")]
pub mod endpoint;
#[cfg(feature = "i2p")]
pub use truchman;
pub mod hash;
pub mod identity;
#[cfg(feature = "alloc")]
pub mod ifac;
pub mod iface;
pub mod iface_mode;
#[cfg(feature = "alloc")]
pub mod instance;
#[cfg(feature = "alloc")]
pub mod link;
#[cfg(feature = "alloc")]
pub mod link_liveness;
#[cfg(feature = "alloc")]
pub mod lossy;
#[cfg(feature = "alloc")]
pub mod msgpack;
#[cfg(feature = "alloc")]
pub mod network_stamp;
#[cfg(feature = "alloc")]
pub mod node;
#[cfg(feature = "tokio")]
pub mod nomadnet;
#[cfg(feature = "alloc")]
pub mod packet;
#[cfg(feature = "alloc")]
pub mod path;
#[cfg(all(test, feature = "alloc"))]
mod probe;
#[cfg(feature = "alloc")]
pub mod proof;
#[cfg(feature = "alloc")]
pub mod ratchet;
#[cfg(feature = "alloc")]
mod rebroadcast;
#[cfg(feature = "alloc")]
pub mod reliable;
#[cfg(feature = "alloc")]
pub mod request;
#[cfg(feature = "alloc")]
pub mod resource;
#[cfg(feature = "alloc")]
pub mod resource_transfer;
pub mod stamp;
#[cfg(feature = "alloc")]
pub mod token;
mod transport;

#[cfg(feature = "alloc")]
pub use address_book::{AddressBook, Peer};
#[cfg(feature = "alloc")]
pub use announce::Announce;
#[cfg(feature = "alloc")]
pub use destination::DestinationName;
pub use hash::{AddressHash, NameHash};
pub use identity::{Identity, PrivateIdentity};
#[cfg(feature = "alloc")]
pub use ifac::Ifac;
#[cfg(feature = "alloc")]
pub use packet::Packet;
#[cfg(feature = "alloc")]
pub use ratchet::{RatchetPolicy, RatchetStore};
#[cfg(feature = "alloc")]
pub use reliable::ReliableChannel;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    Truncated,
    Oversize,
    HopLimit,
    BadKey,
    BadSignature,
    BadIfac,
    DestinationMismatch,
    BadMac,
    BadPadding,
    NotAnAnnounce,
    BadLinkMode,
    NotAProof,
    NotALinkRequest,
    LinkMismatch,
    BadRequest,
    ResourceCorrupt,
    Unsupported,
    CapacityExceeded,
    DecompressionLimit,
    MultiSegmentResource,
    ResourceRejected,
    ResourceTimedOut,
}

impl core::fmt::Display for Error {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        let s = match self {
            Self::Truncated => "input ended mid-field",
            Self::Oversize => "packet exceeds the wire MTU",
            Self::HopLimit => "packet exceeds the hop ceiling",
            Self::BadKey => "invalid public key",
            Self::BadSignature => "signature did not verify",
            Self::BadIfac => "interface access code did not verify",
            Self::DestinationMismatch => "destination hash does not match the announced identity",
            Self::BadMac => "token HMAC did not verify",
            Self::BadPadding => "malformed padding",
            Self::NotAnAnnounce => "packet is not an announce",
            Self::BadLinkMode => "unknown link cipher mode",
            Self::NotAProof => "packet is not a proof",
            Self::NotALinkRequest => "packet is not a link request",
            Self::LinkMismatch => "proof is for a different link",
            Self::BadRequest => "malformed request or response",
            Self::ResourceCorrupt => "reassembled resource does not match its hash",
            Self::Unsupported => "operation needs a disabled feature",
            Self::CapacityExceeded => "peer asked for more state than the capacity policy allows",
            Self::DecompressionLimit => "decompressed resource exceeds the size limit",
            Self::MultiSegmentResource => {
                "multi-segment resource offered to a one-segment receiver"
            }
            Self::ResourceRejected => "resource offer refused by the accept policy",
            Self::ResourceTimedOut => "resource transfer timed out",
        };
        f.write_str(s)
    }
}

impl core::error::Error for Error {}

pub type Result<T> = core::result::Result<T, Error>;
