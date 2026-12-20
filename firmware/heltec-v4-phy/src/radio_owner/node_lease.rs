use lora_phy::DelayNs;
use lora_phy::mod_traits::RadioKind;
use radio_hand::announce_reservation::ActiveLease;
use radio_hand::control::DurableConfig;
use radio_hand::node_relay::RelaySource;

use super::V4RadioOwner;
use crate::store::ReservationError;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NodeLeaseError {
    RadioServiceStarted,
    Store(ReservationError),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InForce {
    relay: RelaySource,
    changed: bool,
}

impl Default for InForce {
    fn default() -> Self {
        Self {
            relay: RelaySource::Unclaimed,
            changed: false,
        }
    }
}

impl InForce {
    pub(super) fn applied(&mut self, configuration: &DurableConfig) {
        let transport = configuration.public.reticulum_transport();
        self.relay = RelaySource::Claimed {
            relay_announces: transport.relay_announces,
            relay_packets: transport.relay_packets,
        };
        self.changed = true;
    }
}

impl<RK: RadioKind, DLY: DelayNs> V4RadioOwner<RK, DLY> {
    pub fn reserve_boot_announce_lease(
        &mut self,
        lease: u64,
    ) -> Result<ActiveLease, NodeLeaseError> {
        if self.receive_armed_once || self.diag.tx_ok != 0 || self.diag.tx_err != 0 {
            return Err(NodeLeaseError::RadioServiceStarted);
        }
        self.store
            .reserve_announce_lease(lease)
            .map_err(NodeLeaseError::Store)
    }

    pub fn relay_in_force(&self) -> RelaySource {
        self.in_force.relay
    }

    pub fn take_config_change(&mut self) -> bool {
        core::mem::take(&mut self.in_force.changed)
    }
}
