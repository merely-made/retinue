#[cfg(feature = "host-uart-low-power")]
compile_error!("the node build is a USB image: `node` excludes `host-uart-low-power`");
#[cfg(feature = "rf-sleep-proof")]
compile_error!("the node build excludes the `rf-sleep-proof` bench");

use lora_phy::DelayNs;
use lora_phy::mod_traits::RadioKind;
use radio_hand::announce_reservation::DEFAULT_LEASE;
use radio_hand::channel::node::{Echo, NodeChannel};
use radio_hand::settings::Settings;
use retinue::node::Node;
use static_cell::StaticCell;

use crate::radio_owner::{NodeLeaseError, V4RadioOwner};

mod bounded_host;
mod control;
mod serve;

pub use serve::serve;

pub type V4NodeChannel = NodeChannel<32, 8, 4>;

static NODE: StaticCell<V4NodeChannel> = StaticCell::new();

#[derive(Debug)]
#[allow(dead_code)]
pub enum NodeRefused {
    Lease(NodeLeaseError),
    Timebase(retinue::announce::TimebaseError),
}

pub fn assemble<RK: RadioKind, DLY: DelayNs>(
    owner: &mut V4RadioOwner<RK, DLY>,
    settings: &Settings,
) -> Result<&'static mut V4NodeChannel, NodeRefused> {
    let lease = owner
        .reserve_boot_announce_lease(DEFAULT_LEASE)
        .map_err(NodeRefused::Lease)?;
    let node = Node::<32, 8, 4>::new(
        retinue::identity::PrivateIdentity::from_secret_bytes(&settings.identity),
        retinue::destination::DestinationName::new("retinue", ["node"]).name_hash(),
    );
    let channel = NodeChannel::new(node, lease, Echo::Off, 0).map_err(NodeRefused::Timebase)?;
    let channel = NODE.init(channel);
    owner.take_config_change();
    channel.follow(owner.relay_in_force(), &owner.profile());
    Ok(channel)
}
