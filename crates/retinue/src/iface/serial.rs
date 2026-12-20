use alloc::string::{String, ToString};
use alloc::vec::Vec;

use std::future::Future;
use std::io;
use std::path::PathBuf;
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::sync::watch;
use tokio::time::{Instant, sleep_until};

use super::ax25::{self, Ax25Header};
use super::hdlc;
use super::kiss::{self, KissTnc, TncConfig};
use crate::announce_admission::AnnounceIngressPolicy;
use crate::endpoint::{Endpoint, InterfaceId, InterfaceSink, OutboundPackets};
use crate::ifac::Ifac;

pub const HW_MTU: usize = 564;
pub const IDLE_RESET: Duration = Duration::from_millis(100);
pub const REOPEN: Duration = Duration::from_secs(5);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Parity {
    #[default]
    None,
    Even,
    Odd,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SerialConfig {
    pub path: PathBuf,
    pub speed: u32,
    pub databits: u8,
    pub parity: Parity,
    pub stopbits: u8,
}

impl SerialConfig {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self {
            path: path.into(),
            speed: 9_600,
            databits: 8,
            parity: Parity::None,
            stopbits: 1,
        }
    }
}

#[derive(Debug)]
pub enum Framing {
    Hdlc,
    Kiss(KissTnc),
    Ax25(Ax25Tnc),
}

#[derive(Debug)]
pub struct Ax25Tnc {
    tnc: KissTnc,
    header: Ax25Header,
}

impl Framing {
    pub fn ax25(header: Ax25Header, config: TncConfig) -> Self {
        let tnc = KissTnc::new(config, None).with_frame_limit(ax25::MAX_FRAME);
        Self::Ax25(Ax25Tnc { tnc, header })
    }

    fn settle(&self) -> Duration {
        match self {
            Self::Hdlc => Duration::from_millis(500),
            Self::Kiss(_) | Self::Ax25(_) => Duration::from_secs(2),
        }
    }

    fn bitrate(&self, speed: u32) -> u64 {
        match self {
            Self::Hdlc => u64::from(speed),
            Self::Kiss(_) | Self::Ax25(_) => kiss::BITRATE_GUESS,
        }
    }

    fn tnc(&mut self) -> Option<&mut KissTnc> {
        match self {
            Self::Hdlc => None,
            Self::Kiss(tnc) | Self::Ax25(Ax25Tnc { tnc, .. }) => Some(tnc),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CarrierStatus {
    Opening,
    Online,
    Down(String),
}

pub struct SerialCarrier<F> {
    pub id: InterfaceId,
    pub status: watch::Receiver<CarrierStatus>,
    pub run: F,
}

pub fn attach(
    endpoint: &Endpoint,
    config: SerialConfig,
    framing: Framing,
    ifac: Option<Ifac>,
) -> io::Result<SerialCarrier<impl Future<Output = ()> + Send + 'static>> {
    config.char_size()?;
    config.stop_bits()?;
    let interface = match ifac {
        Some(ifac) => endpoint.attach_interface_with_ifac(HW_MTU, ifac)?,
        None => endpoint.attach_interface_with_frame_limit(HW_MTU)?,
    };
    let id = interface.id();
    endpoint.set_interface_bitrate(id, Some(framing.bitrate(config.speed)));
    let exempt = AnnounceIngressPolicy {
        enabled: false,
        ..AnnounceIngressPolicy::default()
    };
    endpoint.set_interface_ingress_policy(id, Some(exempt));
    let (outbound, sink) = interface.split();
    let (status_tx, status) = watch::channel(CarrierStatus::Opening);
    let run = run(
        move || port::open(&config),
        outbound,
        sink,
        framing,
        status_tx,
    );
    Ok(SerialCarrier { id, status, run })
}

async fn run<T, F>(
    mut open: F,
    mut outbound: OutboundPackets,
    sink: InterfaceSink,
    mut framing: Framing,
    status: watch::Sender<CarrierStatus>,
) where
    T: AsyncRead + AsyncWrite + Unpin,
    F: FnMut() -> io::Result<T>,
{
    let epoch = Instant::now();
    loop {
        let error = match open() {
            Ok(port) => {
                let settled = Instant::now() + framing.settle();
                if !idle_until(settled, &mut outbound).await {
                    return;
                }
                let _ = status.send(CarrierStatus::Online);
                match run_port(port, &mut outbound, &sink, &mut framing, epoch).await {
                    Ok(()) => return,
                    Err(error) => error,
                }
            }
            Err(error) => error,
        };
        let _ = status.send(CarrierStatus::Down(error.to_string()));
        if !idle_until(Instant::now() + REOPEN, &mut outbound).await {
            return;
        }
        let _ = status.send(CarrierStatus::Opening);
    }
}

async fn idle_until(deadline: Instant, outbound: &mut OutboundPackets) -> bool {
    loop {
        tokio::select! {
            _ = sleep_until(deadline) => return true,
            packet = outbound.recv() => if packet.is_none() { return false },
        }
    }
}

async fn run_port<T>(
    mut io: T,
    outbound: &mut OutboundPackets,
    sink: &InterfaceSink,
    framing: &mut Framing,
    epoch: Instant,
) -> io::Result<()>
where
    T: AsyncRead + AsyncWrite + Unpin,
{
    let now_ms = || u64::try_from(epoch.elapsed().as_millis()).unwrap_or(u64::MAX);
    if let Some(tnc) = framing.tnc() {
        io.write_all(&tnc.startup()).await?;
    }
    let mut deframer = hdlc::Deframer::new();
    let mut last_rx = Instant::now();
    let mut buf = [0_u8; 1024];
    loop {
        let (ready, wake_ms) = match framing.tnc() {
            None => (true, None),
            Some(tnc) => (tnc.is_ready(), tnc.wake_at_ms()),
        };
        let wake = wake_ms.map_or(Instant::now() + Duration::from_secs(3600), |ms| {
            epoch + Duration::from_millis(ms)
        });
        tokio::select! {
            packet = outbound.recv(), if ready => {
                let Some(packet) = packet else { return Ok(()) };
                let Ok(bytes) = outbound.encode(&packet) else { continue };
                let wire = match framing {
                    Framing::Hdlc => hdlc::frame(&bytes),
                    Framing::Kiss(tnc) => tnc.send(&bytes, now_ms()),
                    Framing::Ax25(Ax25Tnc { tnc, header }) => tnc.send(&header.wrap(&bytes), now_ms()),
                };
                io.write_all(&wire).await?;
                io.flush().await?;
            }
            read = io.read(&mut buf) => {
                let count = read?;
                if count == 0 {
                    return Err(io::ErrorKind::UnexpectedEof.into());
                }
                if last_rx.elapsed() > IDLE_RESET {
                    deframer = hdlc::Deframer::new();
                    if let Some(tnc) = framing.tnc() {
                        tnc.reset_partial();
                    }
                }
                last_rx = Instant::now();
                let mut frames = Vec::new();
                match framing {
                    Framing::Hdlc => frames = deframer.push(&buf[..count]),
                    Framing::Kiss(tnc) => tnc.receive(&buf[..count], &mut frames),
                    Framing::Ax25(Ax25Tnc { tnc, .. }) => {
                        let mut wrapped = Vec::new();
                        tnc.receive(&buf[..count], &mut wrapped);
                        frames = wrapped.iter().filter_map(|f| ax25::strip(f)).map(<[u8]>::to_vec).collect();
                    }
                }
                for frame in frames {
                    if let Ok(false) = sink.deliver_frame(&frame) {
                        return Ok(());
                    }
                }
            }
            _ = sleep_until(wake) => {
                if let Some(tnc) = framing.tnc()
                    && let Some(wire) = tnc.poll(now_ms())
                {
                    io.write_all(&wire).await?;
                    io.flush().await?;
                }
            }
        }
    }
}

#[path = "serial_port.rs"]
mod port;

#[cfg(test)]
#[path = "serial_tests.rs"]
mod tests;
