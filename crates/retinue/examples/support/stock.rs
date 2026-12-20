#![allow(dead_code)]

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use retinue::announce::{self, AnnounceBlob, RATCHET_LEN};
use retinue::hash::NameHash;
use retinue::identity::PrivateIdentity;
use retinue::network_stamp::{self, NetworkStamp, NetworkStampPolicy, STAMP_LEN};
use retinue::packet::Packet;

pub fn stock_policy() -> NetworkStampPolicy {
    let version = std::env::var("RETINUE_STOCK_RNS").unwrap_or_else(|_| "1.6.2".into());
    let mut policy = NetworkStampPolicy::for_rns(&version)
        .unwrap_or_else(|| panic!("RETINUE_STOCK_RNS={version}: want 1.6.0, 1.6.1 or 1.6.2"));
    if let Ok(cost) = std::env::var("RETINUE_STOCK_COST") {
        let cost = cost
            .parse::<f64>()
            .ok()
            .and_then(retinue::stamp::StampCost::from_f64)
            .unwrap_or_else(|| panic!("RETINUE_STOCK_COST={cost}: want a number"));
        policy.destination_cost = cost;
        policy.destination_value = cost;
        policy.path_cost = cost;
        policy.path_value = cost;
        policy.link_cost = cost;
    }
    policy
}

pub fn build(
    identity: &PrivateIdentity,
    name_hash: NameHash,
    blob: &AnnounceBlob,
    ratchet: Option<&[u8; RATCHET_LEN]>,
    app_data: &[u8],
) -> Packet {
    let policy = stock_policy();
    if !policy.stamp_destinations {
        return announce::build(identity, name_hash, blob, ratchet, app_data);
    }
    let stamp = destination_stamp(identity, name_hash, &policy);
    announce::build_stamped(identity, name_hash, blob, ratchet, app_data, stamp)
}

fn destination_stamp(
    identity: &PrivateIdentity,
    name_hash: NameHash,
    policy: &NetworkStampPolicy,
) -> NetworkStamp {
    let destination = retinue::destination::destination_hash(name_hash, identity.hash());
    let material = network_stamp::destination_material(destination, identity.public(), name_hash);
    NetworkStamp {
        stamp: mine_destination(material, policy),
        link_cost: policy.link_cost,
    }
}

fn mine_destination(material: [u8; 90], policy: &NetworkStampPolicy) -> [u8; STAMP_LEN] {
    static MINED: OnceLock<Mutex<HashMap<[u8; 90], [u8; STAMP_LEN]>>> = OnceLock::new();
    let cache = MINED.get_or_init(Default::default);
    *cache.lock().unwrap().entry(material).or_insert_with(|| {
        let found = Arc::new(Mutex::new(None));
        let done = Arc::new(AtomicBool::new(false));
        let cost = policy.destination_value;
        std::thread::scope(|scope| {
            for _ in 0..std::thread::available_parallelism().map_or(4, |n| n.get()) {
                let (found, done) = (Arc::clone(&found), Arc::clone(&done));
                scope.spawn(move || {
                    let stamp = network_stamp::generate_detached(
                        &material,
                        cost,
                        u64::MAX,
                        |out| getrandom::fill(out).expect("OS randomness"),
                        || done.load(Ordering::Relaxed),
                    );
                    if let Some(stamp) = stamp {
                        done.store(true, Ordering::Relaxed);
                        found.lock().unwrap().get_or_insert(stamp);
                    }
                });
            }
        });
        found
            .lock()
            .unwrap()
            .expect("a mining thread finds a stamp")
    })
}

pub fn provision_node<const P: usize, const A: usize, const L: usize, const R: usize>(
    node: &mut retinue::node::Node<P, A, L, R>,
) {
    let policy = NetworkStampPolicy {
        max_attempts: node.network_stamp_policy().max_attempts,
        ..stock_policy()
    };
    node.set_network_stamp_policy(policy);
    if policy.stamp_destinations {
        let stamp = mine_destination(node.destination_stamp_material(), &policy);
        assert!(
            node.set_destination_stamp(stamp),
            "the mined stamp meets the node's target"
        );
    }
}

pub fn link_seed(destination: retinue::hash::AddressHash, seed: [u8; 64]) -> [u8; 64] {
    let policy = stock_policy();
    if !policy.always_stamp_links {
        return seed;
    }
    network_stamp::generate_link_seed(
        destination,
        seed,
        policy.link_cost,
        u64::MAX,
        |out| getrandom::fill(out).expect("OS randomness"),
        || false,
    )
    .expect("an unbounded search finds a link stamp")
}
