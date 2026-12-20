use core::fmt::Write as _;

use lora_phy::DelayNs;
use lora_phy::mod_traits::RadioKind;
use radio_hand::applied::{AppliedRadio, Relay};
use radio_hand::link::HostLink;

use super::V4RadioOwner;

impl<RK: RadioKind, DLY: DelayNs> V4RadioOwner<RK, DLY> {
    pub fn applied(&self) -> AppliedRadio {
        #[cfg(feature = "node")]
        let relay = match self.relay_in_force() {
            radio_hand::node_relay::RelaySource::Unclaimed => Relay::Unclaimed,
            radio_hand::node_relay::RelaySource::Claimed {
                relay_announces,
                relay_packets,
            } => Relay::Claimed {
                announces: relay_announces,
                packets: relay_packets,
            },
        };
        #[cfg(not(feature = "node"))]
        let relay = Relay::NotServed;
        AppliedRadio::new(self.region, &self.radio.profile, relay)
    }

    pub(super) async fn probe_applied<L: HostLink>(&self, packet: &[u8], host: &mut L) -> bool {
        let applied = self.applied();
        if radio_hand::applied::is_query(packet) {
            let _ = host.write_all(applied.render().as_str().as_bytes()).await;
            return true;
        }
        if packet == b"sync\n" || packet == b"sync\r\n" {
            let mut reply = radio_face::Text::<16>::empty();
            let _ = write!(
                &mut reply,
                "{:02x} {:04x}\r\n",
                applied.sync_word,
                applied.sync_register()
            );
            let _ = host.write_all(reply.as_str().as_bytes()).await;
            return true;
        }
        false
    }
}
