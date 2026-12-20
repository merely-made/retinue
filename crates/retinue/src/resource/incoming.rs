use alloc::vec;
use alloc::vec::Vec;

use super::{
    Advertisement, DEFAULT_MAX_DECOMPRESSED_SIZE, DEFAULT_MAX_PARTS, FLAG_COMPRESSED,
    HASHMAP_MAX_PARTS, Hmu, MAPHASH_LEN, RANDOM_HASH_LEN, WINDOW_MAX, build_exhausted_request,
    build_request, data_from_content, map_hash, proof, resource_hash,
};
#[cfg(feature = "compression")]
use super::{BoundedDecompressError, decompress_bounded};
use crate::{Error, Result};

pub struct Incoming {
    hash: [u8; 32],
    random_hash: Vec<u8>,
    compressed: bool,
    has_metadata: bool,
    total_parts: usize,
    hashmap: Vec<Option<[u8; MAPHASH_LEN]>>,
    hashmap_height: usize,
    segment_len: usize,
    transfer_size: usize,
    have: Vec<bool>,
    received: usize,
    token: Vec<u8>,
    part_size: Option<usize>,
    tail: Option<Vec<u8>>,
    consecutive: usize,
    window: usize,
    max_parts: usize,
}

impl Incoming {
    pub fn new(adv: &Advertisement) -> Result<Self> {
        Self::new_with_max_parts(adv, DEFAULT_MAX_PARTS)
    }

    pub fn new_with_max_parts(adv: &Advertisement, max_parts: usize) -> Result<Self> {
        if adv.resource_hash.len() != 32 {
            return Err(Error::BadRequest);
        }
        if adv.parts > max_parts as u64 {
            return Err(Error::CapacityExceeded);
        }
        let total_parts = adv.parts as usize;
        let advertised = adv.hashmap.len() / MAPHASH_LEN;
        let transfer_size = usize::try_from(adv.transfer_size).map_err(|_| Error::BadRequest)?;
        if !adv.hashmap.len().is_multiple_of(MAPHASH_LEN)
            || advertised > total_parts
            || (advertised == 0 && total_parts > 0)
            || adv.random_hash.len() != RANDOM_HASH_LEN
            || transfer_size < total_parts
        {
            return Err(Error::BadRequest);
        }
        let mut hash = [0u8; 32];
        hash.copy_from_slice(&adv.resource_hash);
        let mut hashmap = vec![None; total_parts];
        for (slot, m) in hashmap
            .iter_mut()
            .zip(adv.hashmap.as_chunks::<MAPHASH_LEN>().0)
        {
            *slot = Some(*m);
        }
        Ok(Self {
            hash,
            random_hash: adv.random_hash.clone(),
            compressed: adv.flags & FLAG_COMPRESSED != 0,
            has_metadata: adv.has_metadata() && adv.i <= 1,
            total_parts,
            hashmap,
            hashmap_height: advertised,
            segment_len: if advertised < total_parts {
                advertised
            } else {
                HASHMAP_MAX_PARTS
            },
            transfer_size,
            have: vec![false; total_parts],
            received: 0,
            token: Vec::new(),
            part_size: None,
            tail: None,
            consecutive: 0,
            window: HASHMAP_MAX_PARTS,
            max_parts,
        })
    }

    pub fn with_window(mut self, window: usize) -> Self {
        self.set_window(window);
        self
    }

    pub fn set_window(&mut self, window: usize) {
        self.window = window.clamp(1, WINDOW_MAX);
    }

    pub fn is_compressed(&self) -> bool {
        self.compressed
    }

    pub fn has_metadata(&self) -> bool {
        self.has_metadata
    }

    pub fn total_parts(&self) -> usize {
        self.total_parts
    }

    pub fn order_len(&self) -> usize {
        self.hashmap_height
    }

    fn window_range(&self) -> core::ops::Range<usize> {
        self.consecutive..(self.consecutive + self.window).min(self.total_parts)
    }

    pub fn missing_known(&self) -> Vec<[u8; MAPHASH_LEN]> {
        self.window_range()
            .map_while(|i| self.hashmap[i].map(|m| (i, m)))
            .filter(|&(i, _)| !self.have[i])
            .map(|(_, m)| m)
            .collect()
    }

    pub fn next_request(&self) -> (Vec<[u8; MAPHASH_LEN]>, bool) {
        let mut wanted = Vec::new();
        for i in self.window_range().filter(|&i| !self.have[i]) {
            match self.hashmap[i] {
                Some(m) => wanted.push(m),
                None => return (wanted, true),
            }
        }
        (wanted, false)
    }

    pub fn request_with(&self, wanted: &[[u8; MAPHASH_LEN]], exhausted: bool) -> Vec<u8> {
        if exhausted {
            build_exhausted_request(&self.last_known_hash(), &self.hash, wanted)
        } else {
            build_request(&self.hash, wanted)
        }
    }

    pub fn all_known_collected(&self) -> bool {
        self.received == self.hashmap_height
    }

    pub fn have_all_hashes(&self) -> bool {
        self.hashmap_height >= self.total_parts
    }

    pub fn needs_hmu(&self) -> bool {
        self.hashmap
            .get(self.consecutive)
            .is_some_and(|m| m.is_none())
    }

    pub fn request(&self, wanted: &[[u8; MAPHASH_LEN]]) -> Vec<u8> {
        build_request(&self.hash, wanted)
    }

    pub fn solicit_hmu(&self) -> Vec<u8> {
        self.request_with(&[], true)
    }

    fn last_known_hash(&self) -> [u8; MAPHASH_LEN] {
        self.hashmap_height
            .checked_sub(1)
            .and_then(|i| self.hashmap[i])
            .unwrap_or([0u8; MAPHASH_LEN])
    }

    pub fn ingest_hmu(&mut self, hmu: &Hmu) -> usize {
        let Some(start) = usize::try_from(hmu.segment)
            .ok()
            .and_then(|segment| segment.checked_mul(self.segment_len))
        else {
            return 0;
        };
        let mut added = 0;
        for (slot, m) in self.hashmap.iter_mut().skip(start).zip(&hmu.hashes) {
            if slot.is_none() {
                *slot = Some(*m);
                added += 1;
            }
        }
        self.hashmap_height += added;
        added
    }

    pub fn max_parts(&self) -> usize {
        self.max_parts
    }

    pub fn accept_part(&mut self, part: &[u8]) -> bool {
        let m = map_hash(part, &self.random_hash);
        let Some(i) = self
            .window_range()
            .find(|&i| !self.have[i] && self.hashmap[i] == Some(m))
        else {
            return false;
        };
        if !self.place(i, part) {
            return false;
        }
        self.have[i] = true;
        self.received += 1;
        while self.have.get(self.consecutive).is_some_and(|&have| have) {
            self.consecutive += 1;
        }
        true
    }

    fn place(&mut self, i: usize, part: &[u8]) -> bool {
        let last = self.total_parts - 1;
        let part_size = match self.part_size {
            Some(size) => size,
            None if i == last && last > 0 => {
                self.tail = Some(part.to_vec());
                return true;
            }
            None => {
                let size = part.len();
                let fits = if i == last {
                    size == self.transfer_size
                } else {
                    size > 0
                        && size * last < self.transfer_size
                        && self.transfer_size <= size * self.total_parts
                };
                if !fits {
                    return false;
                }
                self.part_size = Some(size);
                self.token = vec![0; self.transfer_size];
                if let Some(tail) = self.tail.take()
                    && !self.write(last, size, &tail)
                {
                    self.have[last] = false;
                    self.received -= 1;
                }
                size
            }
        };
        self.write(i, part_size, part)
    }

    fn write(&mut self, i: usize, part_size: usize, part: &[u8]) -> bool {
        let start = i * part_size;
        let end = (start + part_size).min(self.transfer_size);
        if part.len() != end - start {
            return false;
        }
        self.token[start..end].copy_from_slice(part);
        true
    }

    pub fn is_complete(&self) -> bool {
        self.received == self.total_parts && self.tail.is_none()
    }

    pub fn assemble_token(&self) -> Result<Vec<u8>> {
        self.complete_token().map(<[u8]>::to_vec)
    }

    pub fn take_token(&mut self) -> Result<Vec<u8>> {
        self.complete_token()?;
        Ok(core::mem::take(&mut self.token))
    }

    fn complete_token(&self) -> Result<&[u8]> {
        if self.is_complete() && self.token.len() == self.transfer_size {
            Ok(&self.token)
        } else {
            Err(Error::Truncated)
        }
    }

    pub fn recover(&self, decrypted: &[u8]) -> Result<Vec<u8>> {
        self.recover_with_limit(decrypted, DEFAULT_MAX_DECOMPRESSED_SIZE)
    }

    pub fn recover_with_limit(&self, decrypted: &[u8], max_decompressed: usize) -> Result<Vec<u8>> {
        let body = data_from_content(decrypted)?;
        let data = if self.compressed {
            self.inflate(body, max_decompressed)?
        } else {
            if body.len() > max_decompressed {
                return Err(Error::ResourceCorrupt);
            }
            body.to_vec()
        };
        self.verified(data)
    }

    pub fn recover_owned(
        &self,
        mut decrypted: Vec<u8>,
        max_decompressed: usize,
    ) -> Result<Vec<u8>> {
        let data = if self.compressed {
            self.inflate(data_from_content(&decrypted)?, max_decompressed)?
        } else {
            if data_from_content(&decrypted)?.len() > max_decompressed {
                return Err(Error::ResourceCorrupt);
            }
            decrypted.drain(..RANDOM_HASH_LEN);
            decrypted
        };
        self.verified(data)
    }

    fn inflate(&self, body: &[u8], max_decompressed: usize) -> Result<Vec<u8>> {
        #[cfg(feature = "compression")]
        {
            decompress_bounded(body, max_decompressed).map_err(|e| match e {
                BoundedDecompressError::InvalidData => Error::BadPadding,
                BoundedDecompressError::LimitExceeded => Error::DecompressionLimit,
            })
        }
        #[cfg(not(feature = "compression"))]
        {
            let _ = (body, max_decompressed);
            Err(Error::Unsupported)
        }
    }

    fn verified(&self, data: Vec<u8>) -> Result<Vec<u8>> {
        if self.verify(&data) {
            Ok(data)
        } else {
            Err(Error::ResourceCorrupt)
        }
    }

    pub fn verify(&self, data: &[u8]) -> bool {
        resource_hash(data, &self.random_hash) == self.hash
    }

    pub fn proof(&self, data: &[u8]) -> [u8; 32] {
        proof(data, &self.hash)
    }

    pub fn resource_hash(&self) -> [u8; 32] {
        self.hash
    }
}
