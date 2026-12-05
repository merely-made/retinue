//! The network stamp policy an oracle example runs under: the defaults of the stock RNS
//! release it is paired with, named by `RETINUE_STOCK_RNS` and 1.6.2 when unset.

use retinue::network_stamp::NetworkStampPolicy;

pub fn stock_policy() -> NetworkStampPolicy {
    let version = std::env::var("RETINUE_STOCK_RNS").unwrap_or_else(|_| "1.6.2".into());
    NetworkStampPolicy::for_rns(&version)
        .unwrap_or_else(|| panic!("RETINUE_STOCK_RNS={version}: want 1.6.0, 1.6.1 or 1.6.2"))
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
