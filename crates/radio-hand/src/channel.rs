use embassy_futures::select::{Either3, select3};
use embassy_time::{Duration, Timer};
use lora_phy::DelayNs;
use lora_phy::mod_traits::RadioKind;

use crate::executive::{Executive, Heartbeat};
use crate::link::{Flow, HostLink};

#[cfg(feature = "node")]
pub mod face;
pub mod modem;
#[cfg(feature = "node")]
pub mod node;
pub mod rnode;

pub enum Event<'a> {
    HostBytes(&'a [u8]),
    RadioFrame {
        frame: &'a [u8],
        rssi: i16,
        snr: i16,
    },
    Beat,
    Wake,
}

pub trait ChannelInfo {
    fn at_boundary(&self) -> bool {
        true
    }

    fn heartbeat(&self) -> Option<Duration> {
        None
    }

    fn wake_at(&self) -> Option<embassy_time::Instant> {
        None
    }

    fn without_host(&self) -> bool {
        false
    }

    fn banner(&self) -> bool {
        true
    }
}

#[allow(async_fn_in_trait)]
pub trait Channel<L: HostLink, RK: RadioKind, DLY: DelayNs>: ChannelInfo {
    async fn start(&mut self, exec: &mut Executive<'_, RK, DLY>, link: &mut L) -> Flow;

    async fn serve(
        &mut self,
        exec: &mut Executive<'_, RK, DLY>,
        link: &mut L,
        event: Event<'_>,
    ) -> Flow;

    async fn stop(&mut self, exec: &mut Executive<'_, RK, DLY>, link: &mut L) {
        let _ = (exec, link);
    }
}

#[allow(clippy::large_enum_variant)]
#[cfg(feature = "node")]
pub enum Personality<D, const PEERS: usize = 32, const ACTIONS: usize = 8, const LINKS: usize = 4> {
    Modem(modem::ModemChannel<D>),
    Node(node::NodeChannel<PEERS, ACTIONS, LINKS>),
    Rnode(rnode::RNodeChannel),
}

#[cfg(feature = "node")]
impl<D, const PEERS: usize, const ACTIONS: usize, const LINKS: usize> ChannelInfo
    for Personality<D, PEERS, ACTIONS, LINKS>
{
    fn at_boundary(&self) -> bool {
        match self {
            Personality::Modem(c) => c.at_boundary(),
            Personality::Node(c) => c.at_boundary(),
            Personality::Rnode(c) => c.at_boundary(),
        }
    }

    fn heartbeat(&self) -> Option<Duration> {
        match self {
            Personality::Modem(c) => c.heartbeat(),
            Personality::Node(c) => c.heartbeat(),
            Personality::Rnode(c) => c.heartbeat(),
        }
    }

    fn wake_at(&self) -> Option<embassy_time::Instant> {
        match self {
            Personality::Modem(c) => c.wake_at(),
            Personality::Node(c) => c.wake_at(),
            Personality::Rnode(c) => c.wake_at(),
        }
    }

    fn without_host(&self) -> bool {
        match self {
            Personality::Modem(c) => c.without_host(),
            Personality::Node(c) => c.without_host(),
            Personality::Rnode(c) => c.without_host(),
        }
    }

    fn banner(&self) -> bool {
        match self {
            Personality::Modem(c) => c.banner(),
            Personality::Node(c) => c.banner(),
            Personality::Rnode(c) => c.banner(),
        }
    }
}

#[cfg(feature = "node")]
impl<L, RK, DLY, D, const PEERS: usize, const ACTIONS: usize, const LINKS: usize>
    Channel<L, RK, DLY> for Personality<D, PEERS, ACTIONS, LINKS>
where
    L: HostLink,
    RK: RadioKind,
    DLY: DelayNs,
    D: crate::executive::ChipDiagnostics<RK, DLY>,
{
    async fn start(&mut self, exec: &mut Executive<'_, RK, DLY>, link: &mut L) -> Flow {
        match self {
            Personality::Modem(c) => c.start(exec, link).await,
            Personality::Node(c) => c.start(exec, link).await,
            Personality::Rnode(c) => c.start(exec, link).await,
        }
    }

    async fn serve(
        &mut self,
        exec: &mut Executive<'_, RK, DLY>,
        link: &mut L,
        event: Event<'_>,
    ) -> Flow {
        match self {
            Personality::Modem(c) => c.serve(exec, link, event).await,
            Personality::Node(c) => c.serve(exec, link, event).await,
            Personality::Rnode(c) => c.serve(exec, link, event).await,
        }
    }

    async fn stop(&mut self, exec: &mut Executive<'_, RK, DLY>, link: &mut L) {
        match self {
            Personality::Modem(c) => c.stop(exec, link).await,
            Personality::Node(c) => c.stop(exec, link).await,
            Personality::Rnode(c) => c.stop(exec, link).await,
        }
    }
}

pub async fn await_host<C, L, RK, DLY>(
    channel: &mut C,
    exec: &mut Executive<'_, RK, DLY>,
    host: &mut L,
    heartbeat: &mut Heartbeat,
) where
    C: Channel<L, RK, DLY>,
    L: HostLink,
    RK: RadioKind,
    DLY: DelayNs,
{
    await_host_with_listening(channel, exec, host, heartbeat, false).await
}

pub async fn await_host_with_listening<C, L, RK, DLY>(
    channel: &mut C,
    exec: &mut Executive<'_, RK, DLY>,
    host: &mut L,
    heartbeat: &mut Heartbeat,
    keep_listening: bool,
) where
    C: Channel<L, RK, DLY>,
    L: HostLink,
    RK: RadioKind,
    DLY: DelayNs,
{
    if !channel.without_host() && !keep_listening {
        host.attached().await;
        return;
    }

    loop {
        if host.is_attached() {
            return;
        }
        let _ = exec.ensure_rx().await;
        let mut frame = [0_u8; selvage::MAX_RADIO_FRAME_LEN];
        let woken = select3(
            Timer::after_millis(50),
            exec.wait_rx_irq(),
            heartbeat.next(channel.wake_at()),
        )
        .await;
        match woken {
            Either3::First(()) => {}
            Either3::Second(Ok(())) => {
                exec.note_wait(true);
                let Ok(Some(received)) = exec.collect(&mut frame).await else {
                    continue;
                };
                if !channel.without_host() {
                    continue;
                }
                channel
                    .serve(
                        exec,
                        host,
                        Event::RadioFrame {
                            frame: &frame[..received.len],
                            rssi: received.rssi,
                            snr: received.snr,
                        },
                    )
                    .await;
            }
            Either3::Second(Err(_)) => {}
            Either3::Third(tick) => {
                exec.note_wait(false);
                if channel.without_host() {
                    channel.serve(exec, host, tick).await;
                }
            }
        }
    }
}
