use embassy_time::Duration;
use lora_phy::DelayNs;
use lora_phy::mod_traits::RadioKind;
use radio_hand::channel::{Channel as _, ChannelInfo as _, Event};
use radio_hand::link::HostLink;

use super::V4NodeChannel;
use crate::channels::{self, ControlDemux, ControlFrameStream};
use crate::control_boot::ControlReady;
use crate::control_carrier::{self, ControlCarrier};
use crate::radio_owner::V4RadioOwner;

const EXPIRY_RETRY: Duration = Duration::from_millis(200);

pub struct NodeControl {
    ready: Option<ControlReady>,
    stream: ControlFrameStream,
    carrier: ControlCarrier,
}

impl NodeControl {
    pub const fn new(ready: Option<ControlReady>) -> Self {
        Self {
            ready,
            stream: ControlFrameStream::new(),
            carrier: ControlCarrier::new(),
        }
    }

    pub fn deadline_ms(&self) -> Option<u64> {
        self.ready
            .as_ref()
            .and_then(|ready| ready.runtime.provisional_deadline_ms())
    }

    pub fn claims(&self, packet: &[u8]) -> bool {
        self.stream.in_frame() || packet.contains(&selvage::kiss::FEND)
    }

    pub async fn expire<RK: RadioKind, DLY: DelayNs>(&mut self, owner: &mut V4RadioOwner<RK, DLY>) {
        if let Some(ready) = self.ready.as_mut()
            && !control_carrier::expire_provisional(owner, ready).await
        {
            embassy_time::Timer::after(EXPIRY_RETRY).await;
        }
    }

    pub async fn host_bytes<RK, DLY, L>(
        &mut self,
        owner: &mut V4RadioOwner<RK, DLY>,
        channel: &mut V4NodeChannel,
        host: &mut L,
        packet: &[u8],
    ) where
        RK: RadioKind,
        DLY: DelayNs,
        L: HostLink,
    {
        for &byte in packet {
            match self.stream.demux_byte(channel.at_boundary(), byte) {
                ControlDemux::Ordinary => {
                    let mut exec = owner.executive();
                    let _ = channel
                        .serve(&mut exec, host, Event::HostBytes(&[byte]))
                        .await;
                }
                ControlDemux::Consumed => {}
                ControlDemux::StatusRequest(request) => {
                    if let Some(ready) = self.ready.as_ref() {
                        channels::send_control_status(
                            ready.snapshot.with_query_nonce(request.nonce()),
                            host,
                        )
                        .await;
                    }
                }
                ControlDemux::Command => {
                    if let Some(ready) = self.ready.as_mut() {
                        self.carrier
                            .serve(self.stream.frame(), owner, ready, host)
                            .await;
                    }
                }
            }
        }
    }
}
