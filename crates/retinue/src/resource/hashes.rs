use alloc::vec::Vec;

use super::MAPHASH_LEN;
use crate::hash::full_hash;

pub fn resource_hash(data: &[u8], random_hash: &[u8]) -> [u8; 32] {
    let mut m = Vec::with_capacity(data.len() + random_hash.len());
    m.extend_from_slice(data);
    m.extend_from_slice(random_hash);
    full_hash(&m)
}

pub fn map_hash(part: &[u8], random_hash: &[u8]) -> [u8; MAPHASH_LEN] {
    let mut m = Vec::with_capacity(part.len() + random_hash.len());
    m.extend_from_slice(part);
    m.extend_from_slice(random_hash);
    let h = full_hash(&m);
    let mut out = [0u8; MAPHASH_LEN];
    out.copy_from_slice(&h[..MAPHASH_LEN]);
    out
}

pub fn parse_proof(payload: &[u8]) -> Option<([u8; 32], [u8; 32])> {
    if payload.len() != 64 {
        return None;
    }
    let mut h = [0u8; 32];
    let mut p = [0u8; 32];
    h.copy_from_slice(&payload[..32]);
    p.copy_from_slice(&payload[32..]);
    Some((h, p))
}

pub fn proof(data: &[u8], resource_hash: &[u8; 32]) -> [u8; 32] {
    let mut m = Vec::with_capacity(data.len() + 32);
    m.extend_from_slice(data);
    m.extend_from_slice(resource_hash);
    full_hash(&m)
}
