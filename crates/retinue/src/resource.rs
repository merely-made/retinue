mod advertisement;
#[cfg(feature = "compression")]
mod compression;
mod control;
mod framing;
mod hashes;
mod incoming;
mod map_codec;
mod outgoing;
#[cfg(test)]
mod tests;

pub use advertisement::{Advertisement, advertise};
#[cfg(feature = "compression")]
pub(crate) use compression::{BoundedDecompressError, compress_after, decompress_bounded};
#[cfg(feature = "compression")]
pub use compression::{compress, decompress};
pub use control::{
    Hmu, Request, build_exhausted_request, build_hmu, build_request, parse_hmu, parse_request,
};
pub use framing::{
    content, data_from_content, pack_metadata, split_metadata, split_parts, split_parts_with_size,
};
pub use hashes::{map_hash, parse_proof, proof, resource_hash};
pub use incoming::Incoming;
pub use outgoing::Outgoing;

pub const MAPHASH_LEN: usize = 4;

pub const RANDOM_HASH_LEN: usize = 4;

pub const SDU: usize = 464;

pub const FLAG_ENCRYPTED: u64 = 0x01;
pub const FLAG_COMPRESSED: u64 = 0x02;
pub const FLAG_SPLIT: u64 = 0x04;
pub const FLAG_REQUEST: u64 = 0x08;
pub const FLAG_RESPONSE: u64 = 0x10;
pub const FLAG_METADATA: u64 = 0x20;

pub const METADATA_MAX_SIZE: usize = (1 << 24) - 1;

pub const DEFAULT_MAX_DECOMPRESSED_SIZE: usize = 64 * 1024 * 1024;

pub const HASHMAP_MAX_PARTS: usize = 74;

pub const DEFAULT_MAX_PARTS: usize = 4096;

pub const WINDOW_MAX: usize = 75;

pub const MAX_SEGMENT_SIZE: usize = 1_048_575;
