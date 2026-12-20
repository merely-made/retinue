use alloc::vec::Vec;

use super::{
    Advertisement, FLAG_COMPRESSED, FLAG_ENCRYPTED, FLAG_METADATA, FLAG_REQUEST, FLAG_RESPONSE,
    FLAG_SPLIT, HASHMAP_MAX_PARTS, MAPHASH_LEN, RANDOM_HASH_LEN, Request, SDU, build_hmu, map_hash,
    proof, resource_hash,
};
use crate::hash::full_hash;

const MAX_REROLLS: usize = 8;

pub struct Outgoing {
    hash: [u8; 32],
    original_hash: [u8; 32],
    random_hash: [u8; RANDOM_HASH_LEN],
    compressed: bool,
    has_metadata: bool,
    segment_index: i64,
    total_segments: i64,
    total_data_size: u64,
    request_id: Option<[u8; 16]>,
    is_request: bool,
    token: Vec<u8>,
    part_size: usize,
    map_hashes: Vec<[u8; MAPHASH_LEN]>,
    by_hash: Vec<([u8; MAPHASH_LEN], usize)>,
    expected_proof: [u8; 32],
}

impl Outgoing {
    pub fn new(
        data: &[u8],
        token: &[u8],
        random_hash: [u8; RANDOM_HASH_LEN],
        compressed: bool,
    ) -> Self {
        Self::new_with_part_size(data, token, random_hash, compressed, SDU)
    }

    pub fn new_with_part_size(
        data: &[u8],
        token: &[u8],
        random_hash: [u8; RANDOM_HASH_LEN],
        compressed: bool,
        part_size: usize,
    ) -> Self {
        Self::from_token(data, token.to_vec(), random_hash, compressed, part_size)
    }

    pub fn from_token(
        data: &[u8],
        token: Vec<u8>,
        mut random_hash: [u8; RANDOM_HASH_LEN],
        compressed: bool,
        part_size: usize,
    ) -> Self {
        let part_size = part_size.max(1);
        let mut rerolls = 0;
        let (map_hashes, by_hash) = loop {
            let map_hashes: Vec<_> = token
                .chunks(part_size)
                .map(|part| map_hash(part, &random_hash))
                .collect();
            let mut by_hash: Vec<_> = map_hashes.iter().copied().zip(0..).collect();
            by_hash.sort_unstable();
            let part = |i: usize| &token[i * part_size..((i + 1) * part_size).min(token.len())];
            let collides = by_hash
                .windows(2)
                .any(|pair| pair[0].0 == pair[1].0 && part(pair[0].1) != part(pair[1].1));
            if !collides || rerolls == MAX_REROLLS {
                break (map_hashes, by_hash);
            }
            rerolls += 1;
            let redrawn = full_hash(&random_hash);
            random_hash.copy_from_slice(&redrawn[..RANDOM_HASH_LEN]);
        };
        let hash = resource_hash(data, &random_hash);
        Self {
            hash,
            original_hash: hash,
            random_hash,
            compressed,
            has_metadata: false,
            segment_index: 1,
            total_segments: 1,
            total_data_size: data.len() as u64,
            request_id: None,
            is_request: false,
            expected_proof: proof(data, &hash),
            token,
            part_size,
            map_hashes,
            by_hash,
        }
    }

    pub fn with_segment(
        mut self,
        index: i64,
        total: i64,
        total_data_size: u64,
        original_hash: [u8; 32],
    ) -> Self {
        self.segment_index = index;
        self.total_segments = total;
        self.total_data_size = total_data_size;
        self.original_hash = if index == 1 { self.hash } else { original_hash };
        self
    }

    pub fn with_request_id(mut self, request_id: [u8; 16]) -> Self {
        self.request_id = Some(request_id);
        self
    }

    pub fn with_request(mut self, request_id: [u8; 16]) -> Self {
        self.request_id = Some(request_id);
        self.is_request = true;
        self
    }

    pub fn with_metadata(mut self) -> Self {
        self.has_metadata = true;
        self
    }

    pub fn advertisement(&self) -> Advertisement {
        self.advertisement_with_hash_limit(HASHMAP_MAX_PARTS)
    }

    pub fn advertisement_with_hash_limit(&self, hash_limit: usize) -> Advertisement {
        let n = self
            .map_hashes
            .len()
            .min(hash_limit.clamp(1, HASHMAP_MAX_PARTS));
        let hashmap: Vec<u8> = self.map_hashes[..n]
            .iter()
            .flat_map(|h| h.iter().copied())
            .collect();
        let mut flags = FLAG_ENCRYPTED;
        if self.compressed {
            flags |= FLAG_COMPRESSED;
        }
        if self.request_id.is_some() {
            flags |= if self.is_request {
                FLAG_REQUEST
            } else {
                FLAG_RESPONSE
            };
        }
        if self.has_metadata {
            flags |= FLAG_METADATA;
        }
        if self.total_segments > 1 {
            flags |= FLAG_SPLIT;
        }
        Advertisement {
            transfer_size: self.token.len() as u64,
            data_size: self.total_data_size,
            parts: self.map_hashes.len() as u64,
            resource_hash: self.hash.to_vec(),
            original_hash: self.original_hash.to_vec(),
            random_hash: self.random_hash.to_vec(),
            flags,
            hashmap,
            i: self.segment_index,
            l: self.total_segments,
            q: self.request_id.map(|id| id.to_vec()),
        }
    }

    pub fn part(&self, index: usize) -> Option<&[u8]> {
        let start = index.checked_mul(self.part_size)?;
        self.token
            .get(start..(start + self.part_size).min(self.token.len()))
            .filter(|part| !part.is_empty())
    }

    fn indices_of(&self, m: [u8; MAPHASH_LEN]) -> impl Iterator<Item = usize> + '_ {
        let first = self.by_hash.partition_point(|(h, _)| *h < m);
        self.by_hash[first..]
            .iter()
            .take_while(move |(h, _)| *h == m)
            .map(|&(_, i)| i)
    }

    pub fn copies_of(&self, index: usize) -> impl Iterator<Item = usize> + '_ {
        let m = self.map_hashes.get(index).copied();
        m.into_iter().flat_map(|m| self.indices_of(m))
    }

    pub fn requested_indices(&self, request: &Request) -> Vec<usize> {
        request
            .wanted
            .iter()
            .filter_map(|m| self.indices_of(*m).next())
            .collect()
    }

    pub fn serve(&self, request: &Request) -> Vec<Vec<u8>> {
        self.requested_indices(request)
            .into_iter()
            .filter_map(|i| self.part(i).map(<[u8]>::to_vec))
            .collect()
    }

    pub fn hmu_after(&mut self, last_map_hash: &[u8; MAPHASH_LEN]) -> Vec<u8> {
        self.hmu_after_with_hash_limit(last_map_hash, HASHMAP_MAX_PARTS)
    }

    pub fn hmu_after_with_hash_limit(
        &mut self,
        last_map_hash: &[u8; MAPHASH_LEN],
        hash_limit: usize,
    ) -> Vec<u8> {
        let hash_limit = hash_limit.clamp(1, HASHMAP_MAX_PARTS);
        let start = self
            .indices_of(*last_map_hash)
            .map(|i| i + 1)
            .reduce(|found, next| if found % hash_limit == 0 { found } else { next })
            .unwrap_or(self.map_hashes.len());
        let end = (start + hash_limit).min(self.map_hashes.len());
        let seg = (start / hash_limit) as i64;
        build_hmu(&self.hash, seg, &self.map_hashes[start..end])
    }

    pub fn resource_hash(&self) -> [u8; 32] {
        self.hash
    }

    pub fn random_hash(&self) -> [u8; RANDOM_HASH_LEN] {
        self.random_hash
    }

    pub fn expected_proof(&self) -> [u8; 32] {
        self.expected_proof
    }

    pub fn total_parts(&self) -> usize {
        self.map_hashes.len()
    }
}
