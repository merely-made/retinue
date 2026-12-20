use core::fmt;

use sha2::{Digest, Sha256};

pub const HASH_LEN: usize = 32;

pub const ADDRESS_HASH_LEN: usize = 16;

pub const NAME_HASH_LEN: usize = 10;

pub fn full_hash(data: &[u8]) -> [u8; HASH_LEN] {
    Sha256::digest(data).into()
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct AddressHash([u8; ADDRESS_HASH_LEN]);

impl AddressHash {
    pub const fn from_bytes(bytes: [u8; ADDRESS_HASH_LEN]) -> Self {
        Self(bytes)
    }

    pub fn of(data: &[u8]) -> Self {
        let mut out = [0u8; ADDRESS_HASH_LEN];
        out.copy_from_slice(&full_hash(data)[..ADDRESS_HASH_LEN]);
        Self(out)
    }

    pub fn from_slice(slice: &[u8]) -> Option<Self> {
        let bytes: [u8; ADDRESS_HASH_LEN] = slice.get(..ADDRESS_HASH_LEN)?.try_into().ok()?;
        Some(Self(bytes))
    }

    pub const fn as_bytes(&self) -> &[u8; ADDRESS_HASH_LEN] {
        &self.0
    }

    pub const fn as_slice(&self) -> &[u8] {
        &self.0
    }
}

impl fmt::Debug for AddressHash {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "AddressHash({self})")
    }
}

impl fmt::Display for AddressHash {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for b in &self.0 {
            write!(f, "{b:02x}")?;
        }
        Ok(())
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct NameHash([u8; NAME_HASH_LEN]);

impl NameHash {
    pub const fn from_bytes(bytes: [u8; NAME_HASH_LEN]) -> Self {
        Self(bytes)
    }

    pub fn of(data: &[u8]) -> Self {
        let mut out = [0u8; NAME_HASH_LEN];
        out.copy_from_slice(&full_hash(data)[..NAME_HASH_LEN]);
        Self(out)
    }

    pub fn from_slice(slice: &[u8]) -> Option<Self> {
        let bytes: [u8; NAME_HASH_LEN] = slice.get(..NAME_HASH_LEN)?.try_into().ok()?;
        Some(Self(bytes))
    }

    pub const fn as_bytes(&self) -> &[u8; NAME_HASH_LEN] {
        &self.0
    }

    pub const fn as_slice(&self) -> &[u8] {
        &self.0
    }
}

impl fmt::Debug for NameHash {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "NameHash({self})")
    }
}

impl fmt::Display for NameHash {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for b in &self.0 {
            write!(f, "{b:02x}")?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn truncations_are_prefixes_of_the_full_digest() {
        let data = b"retinue";
        let full = full_hash(data);
        assert_eq!(AddressHash::of(data).as_slice(), &full[..ADDRESS_HASH_LEN]);
        assert_eq!(NameHash::of(data).as_slice(), &full[..NAME_HASH_LEN]);
    }
}
