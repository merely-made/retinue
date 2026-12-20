use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::time::Duration;

use super::{
    DEFAULT_MAX_STORED_MESSAGE_BYTES, PropagationBatch, PropagationEntry, PropagationMessage,
};
use crate::stamp::STAMP_LEN;

pub const PROCESSED_TRANSIENT_ID_TTL: Duration = Duration::from_secs(180 * 24 * 60 * 60);
pub const MAX_PROCESSED_TRANSIENT_IDS: usize = 65_536;

const RESPONSE_OVERHEAD: f64 = 24.0;
const PER_MESSAGE_OVERHEAD: f64 = 16.0;

#[derive(Clone, Debug)]
pub struct PropagationStoreLimits {
    pub max_entries: usize,
    pub max_bytes: usize,
    pub max_message_bytes: usize,
    pub max_age: Duration,
    pub max_per_fetch: usize,
}

impl Default for PropagationStoreLimits {
    fn default() -> Self {
        Self {
            max_entries: 4_096,
            max_bytes: 8 * 1024 * 1024,
            max_message_bytes: DEFAULT_MAX_STORED_MESSAGE_BYTES,
            max_age: Duration::from_secs(30 * 24 * 60 * 60),
            max_per_fetch: 256,
        }
    }
}

impl PropagationStoreLimits {
    pub fn max_submission_bytes(&self) -> usize {
        let message = self
            .max_message_bytes
            .min(self.max_bytes.saturating_sub(STAMP_LEN));
        let entry = message.saturating_add(STAMP_LEN);
        let bin_header = match entry {
            0..=0xff => 2,
            0x100..=0xffff => 3,
            _ => 5,
        };
        entry.saturating_add(1 + 9 + 1 + bin_header)
    }

    pub fn announced_limit_kb(&self) -> f64 {
        self.max_submission_bytes().div_ceil(1_000) as f64
    }
}

#[derive(Clone, Debug)]
pub(super) struct StoredPropagation {
    pub(super) message: PropagationMessage,
    pub(super) stamp: Option<[u8; STAMP_LEN]>,
    pub(super) stamp_value: u16,
    pub(super) received_at: f64,
    bytes: usize,
    pub(super) seq: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StoreRestoreReceipt {
    pub loaded: usize,
    pub duplicates: usize,
    pub rejected_too_large: usize,
    pub expired: usize,
    pub evicted: usize,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StoreReceipt {
    pub inserted: usize,
    pub duplicates: usize,
    pub rejected_too_large: usize,
    pub evicted: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum StoreInsert {
    Inserted { evicted: usize },
    Duplicate,
    TooLarge,
}

#[derive(Clone, Debug, Default)]
pub(super) struct ProcessedIds {
    pub(super) at: HashMap<[u8; 32], f64>,
    pub(super) order: VecDeque<[u8; 32]>,
}

impl ProcessedIds {
    pub(super) fn insert(&mut self, id: [u8; 32], at: f64) {
        if self.at.insert(id, at).is_none() {
            self.order.push_back(id);
        }
        while self.order.len() > MAX_PROCESSED_TRANSIENT_IDS {
            if let Some(oldest) = self.order.pop_front() {
                self.at.remove(&oldest);
            }
        }
    }

    fn prune(&mut self, now: f64) {
        let ttl = PROCESSED_TRANSIENT_ID_TTL.as_secs_f64();
        while let Some(oldest) = self.order.front() {
            if self.at.get(oldest).is_some_and(|seen| now - seen <= ttl) {
                break;
            }
            self.at.remove(oldest);
            self.order.pop_front();
        }
    }
}

#[derive(Clone, Debug)]
pub struct PropagationStore {
    pub(super) limits: PropagationStoreLimits,
    pub(super) entries: HashMap<[u8; 32], StoredPropagation>,
    by_destination: HashMap<[u8; 16], HashSet<[u8; 32]>>,
    by_age: BTreeMap<(u64, u64), [u8; 32]>,
    pub(super) processed: ProcessedIds,
    prioritised: HashSet<[u8; 16]>,
    bytes: usize,
    next_seq: u64,
}

impl PropagationStore {
    pub fn new(limits: PropagationStoreLimits) -> Self {
        Self {
            limits,
            entries: HashMap::new(),
            by_destination: HashMap::new(),
            by_age: BTreeMap::new(),
            processed: ProcessedIds::default(),
            prioritised: HashSet::new(),
            bytes: 0,
            next_seq: 0,
        }
    }

    pub fn limits(&self) -> &PropagationStoreLimits {
        &self.limits
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn bytes(&self) -> usize {
        self.bytes
    }

    pub fn prioritise(&mut self, destination: [u8; 16]) {
        self.prioritised.insert(destination);
    }

    pub fn has_processed(&self, transient_id: &[u8; 32]) -> bool {
        self.processed.at.contains_key(transient_id) || self.entries.contains_key(transient_id)
    }

    pub fn stamp_value(&self, transient_id: &[u8; 32]) -> Option<u16> {
        self.entries
            .get(transient_id)
            .map(|entry| entry.stamp_value)
    }

    pub fn stamped_entry(&self, transient_id: &[u8; 32]) -> Option<PropagationEntry> {
        let entry = self.entries.get(transient_id)?;
        Some(PropagationEntry {
            message: entry.message.clone(),
            stamp: entry.stamp?,
        })
    }

    pub fn ingest(&mut self, batch: &PropagationBatch, now: f64) -> StoreReceipt {
        let scored = batch
            .entries
            .iter()
            .map(|entry| {
                let value = entry.stamp_value();
                (entry.clone(), value)
            })
            .collect();
        self.ingest_scored(scored, now)
    }

    pub(super) fn ingest_scored(
        &mut self,
        entries: Vec<(PropagationEntry, u16)>,
        now: f64,
    ) -> StoreReceipt {
        self.prune(now);
        let mut receipt = StoreReceipt::default();
        for (entry, value) in entries {
            let id = entry.transient_id();
            if self.has_processed(&id) {
                receipt.duplicates += 1;
                continue;
            }
            match self.insert(entry.message, Some(entry.stamp), value, now, now) {
                StoreInsert::Inserted { evicted } => {
                    self.processed.insert(id, now);
                    receipt.inserted += 1;
                    receipt.evicted += evicted;
                }
                StoreInsert::Duplicate => receipt.duplicates += 1,
                StoreInsert::TooLarge => receipt.rejected_too_large += 1,
            }
        }
        receipt
    }

    pub fn prune(&mut self, now: f64) -> usize {
        let max_age = self.limits.max_age.as_secs_f64();
        let mut expired = 0;
        while let Some((_, id)) = self.by_age.first_key_value() {
            let id = *id;
            if now - self.entries[&id].received_at <= max_age {
                break;
            }
            self.remove(&id);
            expired += 1;
        }
        self.processed.prune(now);
        expired
    }

    pub(super) fn acknowledge(&mut self, destination: [u8; 16], handled: &[[u8; 32]]) -> usize {
        handled
            .iter()
            .filter(|id| self.holds(destination, id) && self.remove(id))
            .count()
    }

    pub(super) fn offer(&self, destination: [u8; 16]) -> Vec<[u8; 32]> {
        let Some(ids) = self.by_destination.get(&destination) else {
            return Vec::new();
        };
        let mut sized: Vec<(usize, u64, [u8; 32])> = ids
            .iter()
            .map(|id| (self.entries[id].bytes, self.entries[id].seq, *id))
            .collect();
        sized.sort_unstable();
        sized
            .into_iter()
            .take(self.limits.max_per_fetch)
            .map(|(_, _, id)| id)
            .collect()
    }

    pub(super) fn select(
        &self,
        destination: [u8; 16],
        wanted: &[[u8; 32]],
        budget: Option<f64>,
    ) -> Vec<PropagationMessage> {
        let mut packed = RESPONSE_OVERHEAD;
        let mut selected = Vec::new();
        for id in wanted {
            if selected.len() == self.limits.max_per_fetch {
                break;
            }
            if !self.holds(destination, id) {
                continue;
            }
            let entry = &self.entries[id];
            let next = packed + entry.bytes as f64 + PER_MESSAGE_OVERHEAD;
            if budget.is_some_and(|budget| next > budget) {
                continue;
            }
            packed = next;
            selected.push(entry.message.clone());
        }
        selected
    }

    fn holds(&self, destination: [u8; 16], id: &[u8; 32]) -> bool {
        self.entries
            .get(id)
            .is_some_and(|entry| entry.message.destination == destination)
    }

    pub(super) fn insert(
        &mut self,
        message: PropagationMessage,
        stamp: Option<[u8; STAMP_LEN]>,
        stamp_value: u16,
        received_at: f64,
        now: f64,
    ) -> StoreInsert {
        match self.insert_unbounded(message, stamp, stamp_value, received_at) {
            StoreInsert::Inserted { .. } => StoreInsert::Inserted {
                evicted: self.evict(now),
            },
            refused => refused,
        }
    }

    pub(super) fn insert_unbounded(
        &mut self,
        message: PropagationMessage,
        stamp: Option<[u8; STAMP_LEN]>,
        stamp_value: u16,
        received_at: f64,
    ) -> StoreInsert {
        let id = message.transient_id();
        if self.entries.contains_key(&id) {
            return StoreInsert::Duplicate;
        }
        let message_bytes = 16 + message.encrypted.len();
        let bytes = message_bytes + stamp.map_or(0, |_| STAMP_LEN);
        if message_bytes > self.limits.max_message_bytes || bytes > self.limits.max_bytes {
            return StoreInsert::TooLarge;
        }
        self.by_destination
            .entry(message.destination)
            .or_default()
            .insert(id);
        self.by_age
            .insert((age_key(received_at), self.next_seq), id);
        self.entries.insert(
            id,
            StoredPropagation {
                message,
                stamp,
                stamp_value,
                received_at,
                bytes,
                seq: self.next_seq,
            },
        );
        self.next_seq += 1;
        self.bytes += bytes;
        StoreInsert::Inserted { evicted: 0 }
    }

    fn over_capacity(&self) -> bool {
        self.entries.len() > self.limits.max_entries || self.bytes > self.limits.max_bytes
    }

    pub(super) fn evict(&mut self, now: f64) -> usize {
        if !self.over_capacity() {
            return 0;
        }
        let mut ranked: Vec<(f64, u64, [u8; 32])> = self
            .entries
            .iter()
            .map(|(id, entry)| (self.weight(entry, now), entry.seq, *id))
            .collect();
        ranked.sort_unstable_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
        let mut evicted = 0;
        for (_, _, id) in ranked {
            if !self.over_capacity() {
                break;
            }
            self.remove(&id);
            evicted += 1;
        }
        evicted
    }

    fn weight(&self, entry: &StoredPropagation, now: f64) -> f64 {
        let age_weight = ((now - entry.received_at) / (4.0 * 24.0 * 60.0 * 60.0)).max(1.0);
        let priority = if self.prioritised.contains(&entry.message.destination) {
            0.1
        } else {
            1.0
        };
        priority * age_weight * entry.bytes as f64
    }

    fn remove(&mut self, id: &[u8; 32]) -> bool {
        let Some(entry) = self.entries.remove(id) else {
            return false;
        };
        self.bytes -= entry.bytes;
        self.by_age.remove(&(age_key(entry.received_at), entry.seq));
        let destination = entry.message.destination;
        if let Some(ids) = self.by_destination.get_mut(&destination) {
            ids.remove(id);
            if ids.is_empty() {
                self.by_destination.remove(&destination);
            }
        }
        true
    }
}

fn age_key(at: f64) -> u64 {
    let bits = at.to_bits();
    if bits >> 63 == 1 {
        !bits
    } else {
        bits | 1 << 63
    }
}
