use std::collections::{HashMap, HashSet};
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

use crate::stamp::StampCost;
use rmpv::Value;

use super::msgpack::GetRequest;
use super::{
    PropagationAnnounce, PropagationCosts, PropagationEntry, PropagationStore, ServedFetch,
};

pub const STAMP_THROTTLE: Duration = Duration::from_secs(180);
pub const LINK_MAX_INACTIVITY: Duration = Duration::from_secs(3 * 60);

#[derive(Clone, Debug)]
pub struct NodePolicy {
    pub costs: PropagationCosts,
    pub max_transfer_bytes: usize,
    pub allowed: Option<HashSet<[u8; 16]>>,
    pub link_idle: Duration,
}

impl NodePolicy {
    pub fn from_announce(announce: &PropagationAnnounce) -> Self {
        Self {
            costs: announce.costs.clone(),
            max_transfer_bytes: usize::try_from(announce.sync_limit_bytes()).unwrap_or(usize::MAX),
            allowed: None,
            link_idle: LINK_MAX_INACTIVITY,
        }
    }

    pub fn stamp_floor(&self) -> StampCost {
        let floor = (self.costs.propagation.to_f64() - self.costs.flexibility.to_f64()).max(0.0);
        StampCost::from_f64(floor).unwrap_or(StampCost::MAX)
    }

    pub fn allows(&self, identity_hash: &[u8; 16]) -> bool {
        self.allowed
            .as_ref()
            .is_none_or(|allowed| allowed.contains(identity_hash))
    }
}

#[derive(Debug)]
pub struct PropagationNode {
    policy: NodePolicy,
    store: Mutex<PropagationStore>,
    throttled: Mutex<HashMap<[u8; 16], f64>>,
}

impl PropagationNode {
    pub fn new(store: PropagationStore, mut policy: NodePolicy) -> Self {
        policy.max_transfer_bytes = policy
            .max_transfer_bytes
            .min(store.limits().max_submission_bytes());
        Self {
            policy,
            store: Mutex::new(store),
            throttled: Mutex::new(HashMap::new()),
        }
    }

    pub fn policy(&self) -> &NodePolicy {
        &self.policy
    }

    pub fn store(&self) -> MutexGuard<'_, PropagationStore> {
        self.store
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub fn into_store(self) -> PropagationStore {
        self.store
            .into_inner()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub fn is_throttled(&self, identity_hash: &[u8; 16], now: f64) -> bool {
        let mut throttled = self.throttled.lock().unwrap_or_else(|p| p.into_inner());
        throttled.retain(|_, until| *until > now);
        throttled.contains_key(identity_hash)
    }

    pub(super) fn throttle(&self, identity_hash: [u8; 16], now: f64) {
        let mut throttled = self.throttled.lock().unwrap_or_else(|p| p.into_inner());
        throttled.retain(|_, until| *until > now);
        throttled.insert(identity_hash, now + STAMP_THROTTLE.as_secs_f64());
    }

    pub(super) fn answer_get(
        &self,
        destination: [u8; 16],
        request: GetRequest,
        now: f64,
        report: &mut ServedFetch,
    ) -> Value {
        let mut store = self.store();
        store.prune(now);
        let ids = |ids: &[[u8; 32]]| ids.iter().map(|id| Value::Binary(id.to_vec())).collect();
        match request {
            GetRequest::Offer => {
                report.offered = store.offer(destination);
                Value::Array(ids(&report.offered))
            }
            GetRequest::Fetch {
                wanted,
                handled,
                limit_kb,
            } => {
                report.acknowledged += store.acknowledge(destination, &handled);
                let messages = store.select(destination, &wanted, limit_kb.map(|kb| kb * 1_000.0));
                if !wanted.is_empty() {
                    report.served = messages.iter().map(|m| m.transient_id()).collect();
                    report.served_total += messages.len();
                }
                Value::Array(
                    messages
                        .iter()
                        .map(|message| Value::Binary(message.encode()))
                        .collect(),
                )
            }
        }
    }
}

pub(super) fn score_stamps(
    entries: Vec<PropagationEntry>,
    floor: StampCost,
) -> (Vec<(PropagationEntry, u16)>, usize) {
    let total = entries.len();
    let valid: Vec<_> = entries
        .into_iter()
        .filter_map(|entry| {
            let (value, valid) = entry.score_stamp_cost(floor);
            valid.then_some((entry, value))
        })
        .collect();
    let invalid = total - valid.len();
    (valid, invalid)
}
