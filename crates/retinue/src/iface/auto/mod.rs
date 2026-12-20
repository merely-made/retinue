use alloc::string::String;
use alloc::vec::Vec;

use std::net::Ipv6Addr;
use std::time::Duration;

use super::netinfo::NetIf;
use crate::endpoint::IfacePolicy;
use crate::ifac::Ifac;
use crate::node::InterfaceMode;

pub use crate::auto::{AddrType, DATA_PORT, DEFAULT_GROUP, DISCOVERY_PORT, Scope};
pub use handle::{AdoptedStatus, AutoCounters, AutoHandle, AutoStatus, PeerStatus};

mod attach;
mod handle;
mod peers;
mod run;
pub mod sockets;
mod state;
#[cfg(test)]
mod tests;
#[cfg(all(test, any(target_os = "macos", target_os = "ios")))]
mod tests_loopback;

pub const HW_MTU: usize = 1196;
pub const BITRATE_GUESS: u64 = 10_000_000;
pub const ANNOUNCE_INTERVAL: Duration = Duration::from_millis(1600);
pub const PEER_JOB_INTERVAL: Duration = Duration::from_secs(4);
pub const PEERING_TIMEOUT: Duration = if cfg!(target_os = "android") {
    Duration::from_millis(27_500)
} else {
    Duration::from_secs(22)
};
pub const REVERSE_INTERVAL: Duration = Duration::from_millis(5200);
pub const MCAST_ECHO_TIMEOUT: Duration = Duration::from_millis(6500);
pub const MAX_PEERS: usize = 64;
pub const MIF_LEN: usize = 48;
pub const MIF_TTL: Duration = Duration::from_millis(750);

const DARWIN_IGNORE: [&str; 4] = ["awdl0", "llw0", "lo0", "en5"];
const ANDROID_IGNORE: [&str; 11] = [
    "dummy0", "lo", "tun0", "rmnet0", "rmnet1", "rmnet2", "rmnet3", "rmnet4", "rmnet5", "rmnet6",
    "rmnet7",
];

#[derive(Clone, Debug)]
pub struct AutoConfig {
    pub group_id: Vec<u8>,
    pub scope: Scope,
    pub addr_type: AddrType,
    pub discovery_port: u16,
    pub data_port: u16,
    pub devices: Vec<String>,
    pub ignored_devices: Vec<String>,
    pub ifac: Option<Ifac>,
    pub mode: InterfaceMode,
    pub policy: IfacePolicy,
    pub strict: bool,
    pub multicast_tx: bool,
}

impl Default for AutoConfig {
    fn default() -> Self {
        Self {
            group_id: DEFAULT_GROUP.to_vec(),
            scope: Scope::Link,
            addr_type: AddrType::Temporary,
            discovery_port: DISCOVERY_PORT,
            data_port: DATA_PORT,
            devices: Vec::new(),
            ignored_devices: Vec::new(),
            ifac: None,
            mode: InterfaceMode::Full,
            policy: IfacePolicy::default(),
            strict: true,
            multicast_tx: true,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Adopted {
    pub name: String,
    pub index: u32,
    pub link_local: Ipv6Addr,
    pub all: Vec<Ipv6Addr>,
}

pub fn select(interfaces: &[NetIf], cfg: &AutoConfig) -> Vec<Adopted> {
    let darwin = cfg!(any(target_os = "macos", target_os = "ios"));
    let android = cfg!(target_os = "android");
    let listed = |list: &[String], name: &str| list.iter().any(|n| n == name);
    let mut adopted = Vec::new();
    for netif in interfaces {
        let name = netif.name.as_str();
        let allowed = listed(&cfg.devices, name);
        let skipped = (darwin && DARWIN_IGNORE.contains(&name) && !allowed)
            || (android && ANDROID_IGNORE.contains(&name) && !allowed)
            || listed(&cfg.ignored_devices, name)
            || name == "lo0"
            || (!cfg.devices.is_empty() && !allowed)
            || (cfg.strict && !(netif.up && netif.multicast));
        if let (false, Some(&link_local)) = (skipped, netif.link_local.last()) {
            adopted.push(Adopted {
                name: netif.name.clone(),
                index: netif.index,
                link_local,
                all: netif.link_local.clone(),
            });
        }
    }
    adopted
}

pub(crate) fn keep_link_local(current: Ipv6Addr, now: &[Ipv6Addr]) -> Option<Ipv6Addr> {
    if now.contains(&current) {
        Some(current)
    } else {
        now.last().copied()
    }
}
