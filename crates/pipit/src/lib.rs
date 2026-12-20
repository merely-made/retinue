#![cfg_attr(doctest, doc = include_str!("../tests/doctests.md"))]
#![no_std]
#![forbid(unsafe_code)]

#[cfg(feature = "alloc")]
extern crate alloc;
#[cfg(test)]
extern crate std;

pub mod adpcm;
pub mod clip;
pub mod lpc10;
mod math;

pub use clip::{ClipHeader, ClipParams, Codec, HEADER_LEN, MAGIC, MAX_FRAME_SAMPLES, VERSION};

#[cfg(feature = "alloc")]
pub use clip::{decode_clip, encode_clip};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Error {
    ShortBuffer,
    Truncated,
    BadMagic,
    UnsupportedVersion(u8),
    UnknownCodec(u8),
    UnsupportedMode(u8),
    InvalidHeader,
    InvalidState,
    TooLong,
}

impl core::fmt::Display for Error {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::ShortBuffer => write!(f, "output buffer too small"),
            Self::Truncated => write!(f, "input ended early"),
            Self::BadMagic => write!(f, "not a pipit clip"),
            Self::UnsupportedVersion(v) => write!(f, "unsupported clip version {v}"),
            Self::UnknownCodec(id) => write!(f, "unknown codec id {id}"),
            Self::UnsupportedMode(m) => write!(f, "unsupported codec mode {m}"),
            Self::InvalidHeader => write!(f, "invalid clip header"),
            Self::InvalidState => write!(f, "invalid coder state in frame"),
            Self::TooLong => write!(f, "audio too long for the container"),
        }
    }
}

impl core::error::Error for Error {}
