use alloc::collections::{BTreeMap, VecDeque};
use alloc::vec::Vec;

use crate::announce::AnnounceBlob;
use crate::hash::AddressHash;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AnnounceFreshnessConfig {
    pub destination_capacity: usize,
    pub blob_capacity: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AnnounceFreshnessConfigError {
    ZeroDestinationCapacity,
    ZeroBlobCapacity,
}

impl core::fmt::Display for AnnounceFreshnessConfigError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::ZeroDestinationCapacity => {
                f.write_str("announce freshness destination capacity is zero")
            }
            Self::ZeroBlobCapacity => f.write_str("announce freshness blob capacity is zero"),
        }
    }
}

impl core::error::Error for AnnounceFreshnessConfigError {}

impl AnnounceFreshnessConfig {
    fn validate(self) -> Result<Self, AnnounceFreshnessConfigError> {
        if self.destination_capacity == 0 {
            Err(AnnounceFreshnessConfigError::ZeroDestinationCapacity)
        } else if self.blob_capacity == 0 {
            Err(AnnounceFreshnessConfigError::ZeroBlobCapacity)
        } else {
            Ok(self)
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AnnounceFreshnessCandidate {
    pub destination: AddressHash,
    pub blob: AnnounceBlob,
}

impl AnnounceFreshnessCandidate {
    pub const fn timebase(self) -> u64 {
        self.blob.timebase()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AnnounceFreshnessAccept {
    FirstSighting,
    NewerTimebase,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AnnounceFreshnessReject {
    Replay,
    StaleTimebase,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AnnounceFreshnessDecision {
    Accept(AnnounceFreshnessAccept),
    Reject(AnnounceFreshnessReject),
}

impl AnnounceFreshnessDecision {
    pub const fn is_accepted(self) -> bool {
        matches!(self, Self::Accept(_))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AnnounceFreshnessRecord {
    pub evicted_blob: Option<AnnounceBlob>,
    pub evicted_destination: Option<AddressHash>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AnnounceFreshnessReconfigure {
    pub evicted_blobs: usize,
    pub evicted_destinations: Vec<AddressHash>,
}

#[derive(Clone, Debug)]
struct Row {
    timebase: u64,
    blobs: VecDeque<AnnounceBlob>,
    order: u64,
}

#[derive(Clone, Debug)]
pub struct AnnounceFreshness {
    config: AnnounceFreshnessConfig,
    rows: BTreeMap<AddressHash, Row>,
    by_age: BTreeMap<u64, AddressHash>,
    next_order: u64,
}

impl AnnounceFreshness {
    pub fn new(config: AnnounceFreshnessConfig) -> Result<Self, AnnounceFreshnessConfigError> {
        Ok(Self {
            config: config.validate()?,
            rows: BTreeMap::new(),
            by_age: BTreeMap::new(),
            next_order: 0,
        })
    }

    pub const fn config(&self) -> AnnounceFreshnessConfig {
        self.config
    }

    pub fn reconfigure(
        &mut self,
        config: AnnounceFreshnessConfig,
    ) -> Result<AnnounceFreshnessReconfigure, AnnounceFreshnessConfigError> {
        self.config = config.validate()?;
        let mut evicted_blobs = 0;
        for row in self.rows.values_mut() {
            let excess = row.blobs.len().saturating_sub(config.blob_capacity);
            row.blobs.drain(..excess);
            evicted_blobs += excess;
        }
        let mut evicted_destinations = Vec::new();
        while self.rows.len() > config.destination_capacity {
            evicted_destinations.extend(self.evict_oldest());
        }
        Ok(AnnounceFreshnessReconfigure {
            evicted_blobs,
            evicted_destinations,
        })
    }

    pub fn evaluate(
        &self,
        candidate: AnnounceFreshnessCandidate,
        route_live: bool,
    ) -> AnnounceFreshnessDecision {
        let Some(row) = self.rows.get(&candidate.destination).filter(|_| route_live) else {
            return AnnounceFreshnessDecision::Accept(AnnounceFreshnessAccept::FirstSighting);
        };
        if candidate.timebase() > row.timebase {
            AnnounceFreshnessDecision::Accept(AnnounceFreshnessAccept::NewerTimebase)
        } else if row.blobs.contains(&candidate.blob) {
            AnnounceFreshnessDecision::Reject(AnnounceFreshnessReject::Replay)
        } else {
            AnnounceFreshnessDecision::Reject(AnnounceFreshnessReject::StaleTimebase)
        }
    }

    pub fn record_accepted(
        &mut self,
        candidate: AnnounceFreshnessCandidate,
        accepted: AnnounceFreshnessAccept,
    ) -> AnnounceFreshnessRecord {
        let order = self.take_order();
        let mut record = AnnounceFreshnessRecord {
            evicted_blob: None,
            evicted_destination: None,
        };
        if let Some(row) = self.rows.get_mut(&candidate.destination) {
            self.by_age.remove(&row.order);
            if accepted == AnnounceFreshnessAccept::FirstSighting {
                row.blobs.clear();
            }
            if row.blobs.len() >= self.config.blob_capacity {
                record.evicted_blob = row.blobs.pop_front();
            }
            row.blobs.push_back(candidate.blob);
            row.timebase = candidate.timebase();
            row.order = order;
        } else {
            if self.rows.len() >= self.config.destination_capacity {
                record.evicted_destination = self.evict_oldest();
            }
            self.rows.insert(
                candidate.destination,
                Row {
                    timebase: candidate.timebase(),
                    blobs: VecDeque::from([candidate.blob]),
                    order,
                },
            );
        }
        self.by_age.insert(order, candidate.destination);
        record
    }

    fn evict_oldest(&mut self) -> Option<AddressHash> {
        let (_, destination) = self.by_age.pop_first()?;
        self.rows.remove(&destination);
        Some(destination)
    }

    fn take_order(&mut self) -> u64 {
        if self.next_order == u64::MAX {
            let ordered = core::mem::take(&mut self.by_age);
            for (rank, destination) in (0..).zip(ordered.into_values()) {
                if let Some(row) = self.rows.get_mut(&destination) {
                    row.order = rank;
                }
                self.by_age.insert(rank, destination);
            }
            self.next_order = self.by_age.len() as u64;
        }
        let order = self.next_order;
        self.next_order += 1;
        order
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::announce::ANNOUNCE_NONCE_LEN;

    const DEST_A: AddressHash = AddressHash::from_bytes([0xa1; 16]);
    const DEST_B: AddressHash = AddressHash::from_bytes([0xb2; 16]);
    const DEST_C: AddressHash = AddressHash::from_bytes([0xc3; 16]);
    const LIVE: bool = true;
    const GONE: bool = false;

    fn blob(nonce: u8, timebase: u64) -> AnnounceBlob {
        AnnounceBlob::mint([nonce; ANNOUNCE_NONCE_LEN], timebase).expect("test timebase fits")
    }

    fn candidate(destination: AddressHash, nonce: u8, timebase: u64) -> AnnounceFreshnessCandidate {
        AnnounceFreshnessCandidate {
            destination,
            blob: blob(nonce, timebase),
        }
    }

    fn table(destination_capacity: usize, blob_capacity: usize) -> AnnounceFreshness {
        AnnounceFreshness::new(AnnounceFreshnessConfig {
            destination_capacity,
            blob_capacity,
        })
        .expect("nonzero capacities")
    }

    fn admit(
        freshness: &mut AnnounceFreshness,
        input: AnnounceFreshnessCandidate,
        route_live: bool,
    ) -> AnnounceFreshnessDecision {
        let decision = freshness.evaluate(input, route_live);
        if let AnnounceFreshnessDecision::Accept(accepted) = decision {
            freshness.record_accepted(input, accepted);
        }
        decision
    }

    #[test]
    fn rejects_zero_capacities() {
        assert!(matches!(
            AnnounceFreshness::new(AnnounceFreshnessConfig {
                destination_capacity: 0,
                blob_capacity: 1,
            }),
            Err(AnnounceFreshnessConfigError::ZeroDestinationCapacity)
        ));
        assert!(matches!(
            AnnounceFreshness::new(AnnounceFreshnessConfig {
                destination_capacity: 1,
                blob_capacity: 0,
            }),
            Err(AnnounceFreshnessConfigError::ZeroBlobCapacity)
        ));
    }

    #[test]
    fn evaluate_is_pure_until_the_caller_records() {
        let freshness = table(1, 2);
        let input = candidate(DEST_A, 1, 10);
        for _ in 0..2 {
            assert_eq!(
                freshness.evaluate(input, LIVE),
                AnnounceFreshnessDecision::Accept(AnnounceFreshnessAccept::FirstSighting)
            );
        }
    }

    #[test]
    fn decision_table_follows_rns_emission_order_and_route_liveness() {
        let timebases = [99, 100, 101];
        let nonces = [1, 2];
        let mut cells = 0;
        for timebase in timebases {
            for nonce in nonces {
                for route_live in [LIVE, GONE] {
                    let mut freshness = table(1, 8);
                    freshness.record_accepted(
                        candidate(DEST_A, 1, 100),
                        AnnounceFreshnessAccept::FirstSighting,
                    );
                    let got = freshness.evaluate(candidate(DEST_A, nonce, timebase), route_live);
                    let expected = if !route_live {
                        AnnounceFreshnessDecision::Accept(AnnounceFreshnessAccept::FirstSighting)
                    } else if timebase > 100 {
                        AnnounceFreshnessDecision::Accept(AnnounceFreshnessAccept::NewerTimebase)
                    } else if nonce == 1 && timebase == 100 {
                        AnnounceFreshnessDecision::Reject(AnnounceFreshnessReject::Replay)
                    } else {
                        AnnounceFreshnessDecision::Reject(AnnounceFreshnessReject::StaleTimebase)
                    };
                    assert_eq!(
                        got, expected,
                        "timebase={timebase}, nonce={nonce}, route_live={route_live}"
                    );
                    cells += 1;
                }
            }
        }
        assert_eq!(cells, 12);
    }

    #[test]
    fn a_live_route_orders_by_its_newest_emission() {
        let mut freshness = table(1, 4);
        let first = candidate(DEST_A, 1, 10);
        let newest = candidate(DEST_A, 2, 12);
        assert!(admit(&mut freshness, first, LIVE).is_accepted());
        assert!(admit(&mut freshness, newest, LIVE).is_accepted());

        assert_eq!(
            freshness.evaluate(candidate(DEST_A, 3, 11), LIVE),
            AnnounceFreshnessDecision::Reject(AnnounceFreshnessReject::StaleTimebase)
        );
        assert_eq!(
            freshness.evaluate(first, LIVE),
            AnnounceFreshnessDecision::Reject(AnnounceFreshnessReject::Replay)
        );
        assert_eq!(
            freshness.evaluate(candidate(DEST_A, 4, 13), LIVE),
            AnnounceFreshnessDecision::Accept(AnnounceFreshnessAccept::NewerTimebase)
        );
    }

    #[test]
    fn a_same_blob_after_route_loss_is_a_first_sighting_that_resets_history() {
        let mut freshness = table(1, 4);
        let cached = candidate(DEST_A, 1, 20);
        assert!(admit(&mut freshness, cached, LIVE).is_accepted());
        assert!(admit(&mut freshness, candidate(DEST_A, 2, 30), LIVE).is_accepted());

        assert_eq!(
            admit(&mut freshness, cached, GONE),
            AnnounceFreshnessDecision::Accept(AnnounceFreshnessAccept::FirstSighting)
        );
        assert_eq!(
            freshness.evaluate(cached, LIVE),
            AnnounceFreshnessDecision::Reject(AnnounceFreshnessReject::Replay)
        );
        assert_eq!(
            freshness.evaluate(candidate(DEST_A, 3, 25), LIVE),
            AnnounceFreshnessDecision::Accept(AnnounceFreshnessAccept::NewerTimebase)
        );
    }

    #[test]
    fn blob_capacity_trims_history_without_weakening_emission_order() {
        let mut freshness = table(1, 2);
        let first = candidate(DEST_A, 1, 1);
        freshness.record_accepted(first, AnnounceFreshnessAccept::FirstSighting);
        freshness.record_accepted(
            candidate(DEST_A, 2, 2),
            AnnounceFreshnessAccept::NewerTimebase,
        );
        let record = freshness.record_accepted(
            candidate(DEST_A, 3, 3),
            AnnounceFreshnessAccept::NewerTimebase,
        );

        assert_eq!(record.evicted_blob, Some(first.blob));
        assert_eq!(freshness.rows[&DEST_A].blobs.len(), 2);
        assert_eq!(
            freshness.evaluate(first, LIVE),
            AnnounceFreshnessDecision::Reject(AnnounceFreshnessReject::StaleTimebase),
            "a trimmed blob is still refused, now as stale"
        );
    }

    #[test]
    fn destination_capacity_evicts_the_oldest_accepted_row() {
        let mut freshness = table(2, 2);
        admit(&mut freshness, candidate(DEST_A, 1, 1), GONE);
        admit(&mut freshness, candidate(DEST_B, 1, 1), GONE);
        admit(&mut freshness, candidate(DEST_A, 2, 2), LIVE);
        let record = freshness.record_accepted(
            candidate(DEST_C, 1, 1),
            AnnounceFreshnessAccept::FirstSighting,
        );

        assert_eq!(record.evicted_destination, Some(DEST_B));
        assert_eq!(freshness.rows.len(), 2);
        assert_eq!(freshness.by_age.len(), 2);
        assert!(freshness.rows.contains_key(&DEST_A));
        assert!(freshness.rows.contains_key(&DEST_C));
    }

    #[test]
    fn reconfigure_keeps_valid_state_and_deterministically_trims_new_bounds() {
        let mut freshness = table(3, 3);
        admit(&mut freshness, candidate(DEST_A, 1, 1), GONE);
        admit(&mut freshness, candidate(DEST_A, 2, 2), LIVE);
        admit(&mut freshness, candidate(DEST_B, 1, 1), GONE);

        let outcome = freshness
            .reconfigure(AnnounceFreshnessConfig {
                destination_capacity: 1,
                blob_capacity: 1,
            })
            .expect("valid replacement bounds");
        assert_eq!(outcome.evicted_blobs, 1);
        assert_eq!(outcome.evicted_destinations, [DEST_A]);
        assert_eq!(freshness.rows.len(), 1);
        assert!(freshness.rows.contains_key(&DEST_B));

        let prior = freshness.config();
        assert_eq!(
            freshness.reconfigure(AnnounceFreshnessConfig {
                destination_capacity: 0,
                ..prior
            }),
            Err(AnnounceFreshnessConfigError::ZeroDestinationCapacity)
        );
        assert_eq!(
            freshness.config(),
            prior,
            "invalid replacement leaves state intact"
        );
    }

    #[test]
    fn default_profiles_have_bounded_logical_state_payloads() {
        fn logical_payload(destinations: usize, blobs_per_destination: usize) -> usize {
            core::mem::size_of::<AnnounceFreshness>()
                + destinations
                    * (core::mem::size_of::<(AddressHash, Row)>()
                        + core::mem::size_of::<(u64, AddressHash)>()
                        + blobs_per_destination * core::mem::size_of::<AnnounceBlob>())
        }

        let board_32x8 = logical_payload(32, 8);
        let host_4096x16 = logical_payload(4_096, 16);

        assert!(
            board_32x8 <= 16 * 1024,
            "32x8 logical payload was {board_32x8} bytes"
        );
        assert!(
            host_4096x16 <= 2 * 1024 * 1024,
            "4096x16 logical payload was {host_4096x16} bytes"
        );
    }

    #[test]
    fn acceptance_order_rebases_before_counter_exhaustion() {
        let mut freshness = table(2, 2);
        admit(&mut freshness, candidate(DEST_A, 1, 1), GONE);
        admit(&mut freshness, candidate(DEST_B, 1, 1), GONE);
        freshness.next_order = u64::MAX;

        admit(&mut freshness, candidate(DEST_B, 2, 2), LIVE);
        let record = freshness.record_accepted(
            candidate(DEST_C, 1, 1),
            AnnounceFreshnessAccept::FirstSighting,
        );
        assert_eq!(record.evicted_destination, Some(DEST_A));
    }
}
