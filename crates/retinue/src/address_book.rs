#[allow(unused_imports)]
use alloc::format;

use alloc::vec::Vec;

use alloc::collections::BTreeMap;

use crate::announce::{Announce, RATCHET_LEN};
use crate::hash::{AddressHash, NameHash};
use crate::identity::Identity;

mod retention;
mod snapshot;

pub use retention::{CleanReceipt, Retention};
pub use snapshot::{RestoreReceipt, SnapshotError};

#[derive(Clone, Debug)]
pub struct Peer {
    pub identity: Identity,
    pub name_hash: NameHash,
    pub app_data: Vec<u8>,
    pub ratchet: Option<[u8; RATCHET_LEN]>,
    pub ratchet_received: u64,
    pub announces_seen: u64,
    pub last_heard: u64,
    pub last_used: u64,
    pub retained: bool,
}

pub const DEFAULT_MAX_PEERS: usize = 4096;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ingested {
    Learned,
    Refreshed,
    Refused,
    KeyMismatch,
}

pub struct AddressBook {
    peers: BTreeMap<AddressHash, Peer>,
    max_peers: usize,
    refused: u64,
    evicted: u64,
}

impl Default for AddressBook {
    fn default() -> Self {
        Self::with_max_peers(DEFAULT_MAX_PEERS)
    }
}

impl AddressBook {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_max_peers(max_peers: usize) -> Self {
        Self {
            peers: BTreeMap::new(),
            max_peers,
            refused: 0,
            evicted: 0,
        }
    }

    pub fn refused(&self) -> u64 {
        self.refused
    }

    pub fn evicted(&self) -> u64 {
        self.evicted
    }

    pub fn is_full(&self) -> bool {
        self.peers.len() >= self.max_peers
    }

    pub fn ingest(&mut self, announce: &Announce) -> Ingested {
        self.admit(announce, None, |_| true)
    }

    pub fn ingest_at(
        &mut self,
        announce: &Announce,
        now: u64,
        protected: impl Fn(AddressHash) -> bool,
    ) -> Ingested {
        self.admit(announce, Some(now), protected)
    }

    pub fn key_conflicts(&self, announce: &Announce) -> bool {
        self.peers
            .get(&announce.destination)
            .is_some_and(|peer| peer.identity != announce.identity)
    }

    fn admit(
        &mut self,
        announce: &Announce,
        now: Option<u64>,
        protected: impl Fn(AddressHash) -> bool,
    ) -> Ingested {
        if self.key_conflicts(announce) {
            return Ingested::KeyMismatch;
        }
        if let Some(p) = self.peers.get_mut(&announce.destination) {
            p.name_hash = announce.name_hash;
            p.app_data = announce.app_data.clone();
            if announce.ratchet.is_some() && announce.ratchet != p.ratchet {
                p.ratchet = announce.ratchet;
                p.ratchet_received = now.unwrap_or(0);
            }
            p.announces_seen += 1;
            if let Some(now) = now {
                p.last_heard = p.last_heard.max(now);
            }
            return Ingested::Refreshed;
        }
        if self.is_full() {
            let stalest = self
                .peers
                .iter()
                .filter(|(destination, _)| !protected(**destination))
                .min_by_key(|(_, peer)| peer.last_heard)
                .map(|(destination, _)| *destination);
            match stalest {
                Some(destination) if self.max_peers > 0 => {
                    self.peers.remove(&destination);
                    self.evicted = self.evicted.saturating_add(1);
                }
                _ => {
                    self.refused = self.refused.saturating_add(1);
                    return Ingested::Refused;
                }
            }
        }
        self.peers.insert(
            announce.destination,
            Peer {
                identity: announce.identity,
                name_hash: announce.name_hash,
                app_data: announce.app_data.clone(),
                ratchet: announce.ratchet,
                ratchet_received: announce.ratchet.and(now).unwrap_or(0),
                announces_seen: 1,
                last_heard: now.unwrap_or(0),
                last_used: 0,
                retained: false,
            },
        );
        Ingested::Learned
    }

    pub fn resolve(&self, destination: AddressHash) -> Option<&Peer> {
        self.peers.get(&destination)
    }

    pub fn knows(&self, destination: AddressHash) -> bool {
        self.peers.contains_key(&destination)
    }

    pub fn destinations(&self) -> impl Iterator<Item = AddressHash> + '_ {
        self.peers.keys().copied()
    }

    pub fn len(&self) -> usize {
        self.peers.len()
    }

    pub fn is_empty(&self) -> bool {
        self.peers.is_empty()
    }

    pub fn forget(&mut self, destination: AddressHash) -> Option<Peer> {
        self.peers.remove(&destination)
    }

    pub fn mark_used(&mut self, destination: AddressHash, now: u64) -> bool {
        let Some(peer) = self.peers.get_mut(&destination) else {
            return false;
        };
        if !peer.retained {
            peer.last_used = peer.last_used.max(now);
        }
        true
    }

    pub fn set_retained(&mut self, destination: AddressHash, retained: bool, now: u64) -> bool {
        let Some(peer) = self.peers.get_mut(&destination) else {
            return false;
        };
        if peer.retained && !retained {
            peer.last_used = now;
        }
        peer.retained = retained;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::packet::Packet;

    fn announce(fixture: &str) -> Announce {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/");
        let raw = std::fs::read(format!("{path}{fixture}")).unwrap();
        Announce::decode(&Packet::decode(&raw).unwrap()).unwrap()
    }

    #[test]
    fn a_full_book_refreshes_the_known_and_refuses_the_new() {
        let a = announce("announce_appdata.bin");
        let mut book = AddressBook::with_max_peers(1);

        assert_eq!(book.ingest(&a), Ingested::Learned);
        assert!(book.is_full());

        assert_eq!(book.ingest(&a), Ingested::Refreshed);
        assert_eq!(book.resolve(a.destination).unwrap().announces_seen, 2);
        assert_eq!(book.refused(), 0);

        let mut other = announce("announce_appdata.bin");
        other.destination = AddressHash::from_bytes([0x5A; 16]);
        assert_eq!(book.ingest(&other), Ingested::Refused);
        assert_eq!(book.refused(), 1);
        assert_eq!(book.len(), 1);
        assert!(book.knows(a.destination), "the established peer survives");
        assert!(!book.knows(other.destination));
    }

    fn announce_for(byte: u8) -> Announce {
        let mut a = announce("announce_appdata.bin");
        a.destination = AddressHash::from_bytes([byte; 16]);
        a
    }

    pub(super) fn announce_at(
        book: &mut AddressBook,
        byte: u8,
        ratchet: Option<[u8; RATCHET_LEN]>,
        now: u64,
    ) -> AddressHash {
        let mut a = announce_for(byte);
        a.ratchet = ratchet;
        assert_ne!(book.ingest_at(&a, now, |_| true), Ingested::Refused);
        a.destination
    }

    #[test]
    fn a_full_book_evicts_the_least_recently_heard_unprotected_peer() {
        let (a, b, c) = (announce_for(1), announce_for(2), announce_for(3));
        let mut book = AddressBook::with_max_peers(2);
        assert_eq!(book.ingest_at(&a, 10, |_| false), Ingested::Learned);
        assert_eq!(book.ingest_at(&b, 20, |_| false), Ingested::Learned);
        assert_eq!(book.ingest_at(&a, 30, |_| false), Ingested::Refreshed);
        assert_eq!(book.resolve(a.destination).unwrap().last_heard, 30);

        assert_eq!(book.ingest_at(&c, 40, |_| true), Ingested::Refused);
        assert_eq!(book.refused(), 1);
        assert_eq!(book.evicted(), 0);

        let protect_b = |d: AddressHash| d == b.destination;
        assert_eq!(book.ingest_at(&c, 50, protect_b), Ingested::Learned);
        assert!(!book.knows(a.destination));
        assert!(book.knows(b.destination));
        assert_eq!(book.resolve(c.destination).unwrap().last_heard, 50);
        assert_eq!(book.evicted(), 1);

        assert_eq!(book.ingest_at(&a, 60, |_| false), Ingested::Learned);
        assert!(!book.knows(b.destination));
        assert!(book.knows(c.destination));
        assert_eq!(book.len(), 2);
    }

    #[test]
    fn a_zero_capacity_book_refuses_even_with_eviction() {
        let mut book = AddressBook::with_max_peers(0);
        assert_eq!(
            book.ingest_at(&announce_for(1), 1, |_| false),
            Ingested::Refused
        );
        assert!(book.is_empty());
    }

    #[test]
    fn ingest_and_resolve_a_real_announce() {
        let a = announce("announce_appdata.bin");
        let mut book = AddressBook::new();
        assert!(!book.knows(a.destination));
        book.ingest(&a);

        let peer = book.resolve(a.destination).expect("resolved");
        assert_eq!(peer.identity.hash(), a.identity.hash());
        assert_eq!(peer.app_data, b"retinue-r0-fixture");
        assert_eq!(peer.announces_seen, 1);
        assert!(peer.ratchet.is_none());
    }

    #[test]
    fn a_ratcheted_announce_carries_its_ratchet() {
        let a = announce("announce_ratchet.bin");
        let mut book = AddressBook::new();
        book.ingest(&a);
        assert!(book.resolve(a.destination).unwrap().ratchet.is_some());
    }

    #[test]
    fn a_different_key_for_a_known_destination_is_rejected() {
        let known = announce("announce_appdata.bin");
        let mut book = AddressBook::new();
        book.ingest(&known);

        let mut impostor = known.clone();
        impostor.identity =
            *crate::identity::PrivateIdentity::from_secret_bytes(&[0x7E; 64]).public();
        impostor.app_data = b"impostor".to_vec();
        assert!(book.key_conflicts(&impostor));
        assert!(!book.key_conflicts(&known));
        assert_eq!(book.ingest(&impostor), Ingested::KeyMismatch);
        assert_eq!(
            book.ingest_at(&impostor, 9, |_| false),
            Ingested::KeyMismatch
        );

        let peer = book.resolve(known.destination).unwrap();
        assert_eq!(peer.identity, known.identity);
        assert_eq!(peer.app_data, b"retinue-r0-fixture");
        assert!(peer.ratchet.is_none());
        assert_eq!(peer.announces_seen, 1);

        book.forget(known.destination);
        assert_eq!(book.ingest(&impostor), Ingested::Learned);
    }

    #[test]
    fn re_ingesting_refreshes_rather_than_duplicates() {
        let plain = announce("announce_plain.bin");
        let with_data = announce("announce_appdata.bin");
        assert_eq!(plain.destination, with_data.destination);

        let mut book = AddressBook::new();
        book.ingest(&plain);
        book.ingest(&with_data);
        assert_eq!(book.len(), 1);
        let peer = book.resolve(plain.destination).unwrap();
        assert_eq!(peer.announces_seen, 2);
        assert_eq!(peer.app_data, b"retinue-r0-fixture");
    }
}
