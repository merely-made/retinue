use core::fmt::Write;
use core::net::Ipv6Addr;

use sha2::{Digest, Sha256};

pub const DEFAULT_GROUP: &[u8] = b"reticulum";
pub const DISCOVERY_PORT: u16 = 29716;
pub const DATA_PORT: u16 = 42671;
pub const TOKEN_LEN: usize = 32;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Scope {
    #[default]
    Link,
    Admin,
    Site,
    Organisation,
    Global,
}

impl Scope {
    pub const ALL: [Self; 5] = [
        Self::Link,
        Self::Admin,
        Self::Site,
        Self::Organisation,
        Self::Global,
    ];

    pub const fn nibble(self) -> u16 {
        match self {
            Self::Link => 0x2,
            Self::Admin => 0x4,
            Self::Site => 0x5,
            Self::Organisation => 0x8,
            Self::Global => 0xe,
        }
    }

    pub fn from_config(value: &str) -> Option<Self> {
        let names = ["link", "admin", "site", "organisation", "global"];
        let i = names.iter().position(|n| value.eq_ignore_ascii_case(n))?;
        Some(Self::ALL[i])
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AddrType {
    #[default]
    Temporary,
    Permanent,
}

impl AddrType {
    pub const fn nibble(self) -> u16 {
        match self {
            Self::Temporary => 0x1,
            Self::Permanent => 0x0,
        }
    }

    pub fn from_config(value: &str) -> Self {
        if value.eq_ignore_ascii_case("permanent") {
            Self::Permanent
        } else {
            Self::Temporary
        }
    }
}

pub fn discovery_group(group: &[u8], scope: Scope, kind: AddrType) -> Ipv6Addr {
    let g = Sha256::digest(group);
    let h = |i: usize| u16::from_be_bytes([g[i], g[i + 1]]);
    let prefix = 0xff00 | kind.nibble() << 4 | scope.nibble();
    Ipv6Addr::new(prefix, 0, h(2), h(4), h(6), h(8), h(10), h(12))
}

pub fn descope(addr: Ipv6Addr) -> Ipv6Addr {
    let mut s = addr.segments();
    if s[0] == 0xfe80 {
        s[1] = 0;
    }
    Ipv6Addr::from(s)
}

pub fn peering_token(group: &[u8], addr: &Ipv6Addr) -> [u8; TOKEN_LEN] {
    let mut text = heapless::String::<39>::new();
    write!(text, "{addr}").expect("an IPv6 address is at most 39 characters");
    let mut hash = Sha256::new();
    hash.update(group);
    hash.update(text.as_bytes());
    hash.finalize().into()
}

pub fn token_valid(group: &[u8], src: &Ipv6Addr, datagram: &[u8]) -> bool {
    datagram.get(..TOKEN_LEN) == Some(&peering_token(group, src)[..])
}

#[derive(Clone, Debug)]
pub struct HashRing<const N: usize> {
    entries: [Option<([u8; 32], u64)>; N],
    next: usize,
}

impl<const N: usize> Default for HashRing<N> {
    fn default() -> Self {
        Self {
            entries: [None; N],
            next: 0,
        }
    }
}

impl<const N: usize> HashRing<N> {
    pub fn fresh(&self, hash: &[u8; 32], now_ms: u64, ttl_ms: u64) -> bool {
        self.entries
            .iter()
            .flatten()
            .any(|(h, at)| h == hash && now_ms < at.saturating_add(ttl_ms))
    }

    pub fn insert(&mut self, hash: [u8; 32], now_ms: u64) {
        if N == 0 {
            return;
        }
        self.entries[self.next] = Some((hash, now_ms));
        self.next = (self.next + 1) % N;
    }
}

#[cfg(test)]
mod tests;
