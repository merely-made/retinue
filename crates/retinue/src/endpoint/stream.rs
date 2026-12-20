use alloc::vec;
use alloc::vec::Vec;

use std::io;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll};

use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, DuplexStream, ReadBuf};
use tokio::sync::mpsc;

use crate::channel::StreamDecodeError;
use crate::hash::AddressHash;
use crate::link::Link;
use crate::link_liveness::Liveness;
use crate::token::TOKEN_OVERHEAD;

use super::entropy::next_iv;
use super::facts::{LinkDirection, LinkRemoteFact};
use super::interface::InterfaceId;
use super::runtime::{track, track_drainable};
use super::shared::{LinkEntry, LinkKind, Shared};

const fn link_mdu(mtu: usize) -> usize {
    const IFAC_MIN_SIZE: usize = 1;
    let room = mtu.saturating_sub(IFAC_MIN_SIZE + crate::packet::HEADER_MIN_LEN + TOKEN_OVERHEAD);
    (room / 16 * 16).saturating_sub(1)
}

pub(super) const WRITE_CHUNK: usize = link_mdu(crate::packet::MTU);

pub(super) fn write_chunk_for_mtu(mtu: u32) -> usize {
    link_mdu(mtu as usize).max(1)
}

pub(super) const DUPLEX_BUF: usize = 64 * 1024;

pub(super) const LINK_QUEUE: usize = 256;

pub struct LinkStream {
    pub(super) inner: DuplexStream,
    pub(super) receive_error: Option<Arc<Mutex<Option<StreamFault>>>>,
    pub(super) lost: Arc<AtomicBool>,
    pub(super) link_id: AddressHash,
    pub(super) iface: InterfaceId,
}

impl LinkStream {
    pub fn link_id(&self) -> AddressHash {
        self.link_id
    }

    pub fn interface(&self) -> InterfaceId {
        self.iface
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum StreamFault {
    Decode(StreamDecodeError),
    Unacknowledged,
    Overrun,
}

impl From<StreamDecodeError> for StreamFault {
    fn from(error: StreamDecodeError) -> Self {
        Self::Decode(error)
    }
}

impl AsyncRead for LinkStream {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        if buf.remaining() == 0 {
            return Poll::Ready(Ok(()));
        }
        let before = buf.filled().len();
        match Pin::new(&mut self.inner).poll_read(cx, buf) {
            Poll::Ready(Ok(())) if buf.filled().len() == before => {
                if let Some(error) = self
                    .receive_error
                    .as_ref()
                    .and_then(|state| *state.lock().unwrap())
                {
                    let (kind, message) = match error {
                        StreamFault::Decode(StreamDecodeError::UnsupportedCompression) => (
                            io::ErrorKind::InvalidData,
                            "compressed stream frame unsupported",
                        ),
                        StreamFault::Decode(StreamDecodeError::InvalidCompression) => (
                            io::ErrorKind::InvalidData,
                            "invalid compressed stream frame",
                        ),
                        StreamFault::Decode(StreamDecodeError::DecodedFrameLimitExceeded {
                            ..
                        }) => (
                            io::ErrorKind::InvalidData,
                            "decoded stream frame limit exceeded",
                        ),
                        StreamFault::Unacknowledged => (
                            io::ErrorKind::TimedOut,
                            "reliable link closed: a packet went unproved through every retry",
                        ),
                        StreamFault::Overrun => (
                            io::ErrorKind::Other,
                            "link closed: the reader fell behind and received bytes were lost",
                        ),
                    };
                    Poll::Ready(Err(io::Error::new(kind, message)))
                } else if self.lost.load(Ordering::Acquire) {
                    Poll::Ready(Err(io::Error::new(
                        io::ErrorKind::TimedOut,
                        "link timed out: the peer stopped answering",
                    )))
                } else {
                    Poll::Ready(Ok(()))
                }
            }
            result => result,
        }
    }
}

impl AsyncWrite for LinkStream {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.inner).poll_write(cx, buf)
    }
    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_flush(cx)
    }
    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_shutdown(cx)
    }
}

pub(super) fn register_stream(
    shared: &Arc<Shared>,
    link: Link,
    iface: InterfaceId,
    liveness: Liveness,
    direction: LinkDirection,
    remote: LinkRemoteFact,
) -> Option<LinkStream> {
    let (mine, theirs) = tokio::io::duplex(DUPLEX_BUF);
    let (mut read_half, mut write_half) = tokio::io::split(theirs);
    let (inbound_tx, mut inbound_rx) = mpsc::channel::<Vec<u8>>(LINK_QUEUE);
    let link_id = link.id();
    let write_chunk = write_chunk_for_mtu(link.mtu());
    let lost = Arc::new(AtomicBool::new(false));
    let fault = Arc::new(Mutex::new(None));

    shared.write_diagnostic(|| {
        shared.links.lock().unwrap().insert(
            link_id,
            LinkEntry {
                link: link.clone(),
                kind: LinkKind::BestEffort {
                    inbound: inbound_tx,
                    fault: Arc::clone(&fault),
                },
                iface,
                direction,
                remote,
                liveness,
                lost: Arc::clone(&lost),
            },
        );
        ((), true)
    });

    let inbound_started = track(shared, async move {
        while let Some(bytes) = inbound_rx.recv().await {
            if write_half.write_all(&bytes).await.is_err() {
                break;
            }
        }
        let _ = write_half.shutdown().await;
    });

    let out_link = link;
    let iv_shared = Arc::clone(shared);
    let out_lost = Arc::clone(&lost);
    let outbound_started = track_drainable(shared, async move {
        let mut buf = vec![0u8; write_chunk];
        loop {
            let read = read_half.read(&mut buf).await;
            if out_lost.load(Ordering::Acquire) {
                break;
            }
            match read {
                Ok(0) | Err(_) => {
                    iv_shared.send_on(iface, out_link.close_packet(&next_iv()));
                    iv_shared.remove_link(link_id);
                    break;
                }
                Ok(n) => {
                    let iv = next_iv();
                    iv_shared.send_on(iface, out_link.data_packet(&buf[..n], &iv));
                }
            }
        }
    });

    if !inbound_started || !outbound_started {
        shared.remove_link(link_id);
        return None;
    }

    Some(LinkStream {
        inner: mine,
        receive_error: Some(fault),
        lost,
        link_id,
        iface,
    })
}
