//! The network stamp policy an oracle example runs under: the defaults of the stock RNS
//! release it is paired with, named by `RETINUE_STOCK_RNS` and 1.6.2 when unset.

use retinue::network_stamp::NetworkStampPolicy;

pub fn stock_policy() -> NetworkStampPolicy {
    let version = std::env::var("RETINUE_STOCK_RNS").unwrap_or_else(|_| "1.6.2".into());
    NetworkStampPolicy::for_rns(&version)
        .unwrap_or_else(|| panic!("RETINUE_STOCK_RNS={version}: want 1.6.0, 1.6.1 or 1.6.2"))
}
