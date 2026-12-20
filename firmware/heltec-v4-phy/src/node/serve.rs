use embassy_futures::select::{Either4, select4};
use embassy_time::{Instant, Timer};
use lora_phy::DelayNs;
use lora_phy::mod_traits::RadioKind;
use radio_hand::channel::{Channel as _, ChannelInfo as _, Event};
use radio_hand::executive::Heartbeat;
use radio_hand::link::HostLink;

use super::V4NodeChannel;
use super::bounded_host::BoundedHost;
use super::control::NodeControl;
use crate::control_boot::ControlReady;
use crate::radio_owner::{RxSetupFault, V4RadioOwner};
use crate::{channels, heap, power, wake_input};

pub async fn serve<RK, DLY, L>(
    mut owner: V4RadioOwner<RK, DLY>,
    channel: &'static mut V4NodeChannel,
    control_ready: Option<ControlReady>,
    online: &[u8],
    identity_line: &[u8],
    host: L,
) -> !
where
    RK: RadioKind,
    DLY: DelayNs,
    L: HostLink,
{
    let mut host = BoundedHost::new(host);
    let mut control = NodeControl::new(control_ready);
    let mut heartbeat = Heartbeat::new(channel.heartbeat());

    loop {
        if owner.take_config_change() {
            channel.follow(owner.relay_in_force(), &owner.profile());
        }
        {
            let _awake = power::Awake::new();
            match owner.ensure_rx().await {
                Ok(true) => owner.radio_online(),
                Ok(false) => {}
                Err(RxSetupFault::Prepare) => {
                    owner.radio_fault(5, "RX SETUP");
                    embassy_time::Timer::after_millis(250).await;
                    continue;
                }
                Err(RxSetupFault::Arm) => {
                    owner.radio_fault(5, "RX ARM");
                    embassy_time::Timer::after_millis(250).await;
                    continue;
                }
            }
        }

        let mut host_packet = [0_u8; 64];
        let mut radio_frame = [0_u8; selvage::MAX_RADIO_FRAME_LEN];
        let radio_wait = async {
            if wake_input::radio_is_high() {
                Ok(())
            } else {
                owner.wait_rx_irq().await
            }
        };
        let expiry = async {
            match control.deadline_ms() {
                Some(deadline_ms) => Timer::at(Instant::from_millis(deadline_ms)).await,
                None => core::future::pending::<()>().await,
            }
        };
        let woken = select4(
            host.read(&mut host_packet),
            radio_wait,
            heartbeat.next(channel.wake_at()),
            expiry,
        )
        .await;
        let _awake = power::Awake::new();
        match woken {
            Either4::Second(Ok(())) => {
                let Some(frame) = (match owner.collect(&mut radio_frame).await {
                    Ok(frame) => frame,
                    Err(_) => {
                        owner.radio_fault(6, "RADIO RX");
                        continue;
                    }
                }) else {
                    continue;
                };
                let mut exec = owner.executive();
                let _ = channel
                    .serve(
                        &mut exec,
                        &mut host,
                        Event::RadioFrame {
                            frame: &radio_frame[..frame.len],
                            rssi: frame.rssi,
                            snr: frame.snr,
                        },
                    )
                    .await;
            }
            Either4::Second(Err(_)) => owner.radio_fault(6, "RADIO RX"),
            Either4::Third(tick) => {
                let mut exec = owner.executive();
                let _ = channel.serve(&mut exec, &mut host, tick).await;
            }
            Either4::Fourth(()) => control.expire(&mut owner).await,
            Either4::First(Err(_)) | Either4::First(Ok(0)) => {}
            Either4::First(Ok(length)) => {
                owner.note_host_activity();
                let packet = &host_packet[..length];
                if control.claims(packet) {
                    control
                        .host_bytes(&mut owner, channel, &mut host, packet)
                        .await;
                    continue;
                }
                if channel.at_boundary() {
                    if packet == b"heap\n" || packet == b"heap\r\n" {
                        let _ = host.write_all(heap::report().as_str().as_bytes()).await;
                        continue;
                    }
                    if matches!(
                        owner.probe(packet, online, identity_line, &mut host).await,
                        channels::Outcome::Served
                    ) {
                        continue;
                    }
                }
                let mut exec = owner.executive();
                let _ = channel
                    .serve(&mut exec, &mut host, Event::HostBytes(packet))
                    .await;
            }
        }
    }
}
