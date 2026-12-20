use alloc::vec::Vec;

use super::{METADATA_MAX_SIZE, RANDOM_HASH_LEN, SDU, map_hash};
use crate::{Error, Result};

const METADATA_LEN_BYTES: usize = 3;

pub fn pack_metadata(metadata: &[u8]) -> Result<Vec<u8>> {
    if metadata.len() > METADATA_MAX_SIZE {
        return Err(Error::CapacityExceeded);
    }
    let mut out = Vec::with_capacity(METADATA_LEN_BYTES + metadata.len());
    out.extend_from_slice(&(metadata.len() as u32).to_be_bytes()[1..]);
    out.extend_from_slice(metadata);
    Ok(out)
}

pub fn split_metadata(data: &mut Vec<u8>) -> Result<Vec<u8>> {
    let len = data
        .get(..METADATA_LEN_BYTES)
        .ok_or(Error::Truncated)?
        .iter()
        .fold(0_usize, |len, &b| (len << 8) | usize::from(b));
    let end = METADATA_LEN_BYTES + len;
    let metadata = data
        .get(METADATA_LEN_BYTES..end)
        .ok_or(Error::Truncated)?
        .to_vec();
    data.drain(..end);
    Ok(metadata)
}

pub fn content(data: &[u8], random_hash: &[u8]) -> Vec<u8> {
    let mut c = Vec::with_capacity(random_hash.len() + data.len());
    c.extend_from_slice(random_hash);
    c.extend_from_slice(data);
    c
}

pub fn data_from_content(content: &[u8]) -> Result<&[u8]> {
    content.get(RANDOM_HASH_LEN..).ok_or(Error::Truncated)
}

pub fn split_parts(token: &[u8], random_hash: &[u8]) -> (Vec<Vec<u8>>, Vec<u8>) {
    split_parts_with_size(token, random_hash, SDU)
}

pub fn split_parts_with_size(
    token: &[u8],
    random_hash: &[u8],
    part_size: usize,
) -> (Vec<Vec<u8>>, Vec<u8>) {
    let mut parts = Vec::new();
    let mut hashmap = Vec::new();
    for chunk in token.chunks(part_size.clamp(1, SDU)) {
        hashmap.extend_from_slice(&map_hash(chunk, random_hash));
        parts.push(chunk.to_vec());
    }
    (parts, hashmap)
}
