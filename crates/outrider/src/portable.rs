mod message;
pub(crate) mod msgpack;
#[cfg(test)]
mod tests;

pub use message::{
    CodecError, DESTINATION_LEN, Decoded, HEADER_LEN, Payload, SIGNATURE_LEN, SOURCE_LEN, StrParts,
    decode, encode_payload, message_id, signing_bytes,
};
#[cfg(feature = "codec")]
pub(crate) use message::{hashed_identity, parse};
#[cfg(feature = "codec")]
pub(crate) use msgpack::{write_bin, write_f64, write_text};
