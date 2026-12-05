//! The network stamp policy an oracle example runs under: the defaults of the stock RNS
//! release it is paired with, named by `RETINUE_STOCK_RNS` and 1.6.2 when unset.

use retinue::network_stamp::NetworkStampPolicy;

pub fn stock_policy() -> NetworkStampPolicy {
    let version = std::env::var("RETINUE_STOCK_RNS").unwrap_or_else(|_| "1.6.2".into());
    let mut policy = NetworkStampPolicy::for_rns(&version)
        .unwrap_or_else(|| panic!("RETINUE_STOCK_RNS={version}: want 1.6.0, 1.6.1 or 1.6.2"));
    // The gate runners give both sides one cheap cost, as `stock_rules.py` describes.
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

/// How long to wait for a stock announce. Stock 1.6.1 and later mine a destination stamp
/// in Python first, about 2^23.5 hashes at 1.6.2's cost, so this can take minutes.
/// `OUTRIDER_RECEIVE_SECS` overrides the default of 300 s.
#[allow(dead_code)]
pub fn announce_wait() -> std::time::Duration {
    let secs = std::env::var("OUTRIDER_RECEIVE_SECS")
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(300);
    std::time::Duration::from_secs(secs)
}
