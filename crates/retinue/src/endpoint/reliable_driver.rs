use alloc::vec::Vec;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::mpsc;

use crate::identity::Identity;
use crate::link::{self, CTX_CHANNEL, CTX_LINKCLOSE, CTX_LINKIDENTIFY, Inbound, Link};
use crate::link_liveness::Liveness;
use crate::packet::{Packet, PacketType};
use crate::reliable::ReliableChannel;

use super::entropy::next_iv;
use super::facts::{LinkDirection, LinkRemoteFact};
use super::interface::InterfaceId;
use super::runtime::track_drainable;
use super::shared::{LinkEntry, LinkKind, Shared};
use super::stream::{DUPLEX_BUF, LINK_QUEUE, LinkStream, StreamFault, WRITE_CHUNK};

const RELIABLE_TICK_MS: u64 = 50;

const IDENTIFY_MAX_SENDS: u32 = 4;

pub(super) fn register_reliable_stream(
    shared: &Arc<Shared>,
    link: Link,
    iface: InterfaceId,
    liveness: Liveness,
    peer: Option<Identity>,
    direction: LinkDirection,
    remote: LinkRemoteFact,
) -> Option<LinkStream> {
    let (mine, theirs) = tokio::io::duplex(DUPLEX_BUF);
    let (mut read_half, mut write_half) = tokio::io::split(theirs);
    let (pkt_tx, mut pkt_rx) = mpsc::channel::<Packet>(LINK_QUEUE);
    let link_id = link.id();
    let lost = Arc::new(AtomicBool::new(false));
    let initial_rtt_ms = shared
        .reliable_initial_rtt_ms
        .load(Ordering::Relaxed)
        .max(liveness.rtt().unwrap_or(0));

    shared.write_diagnostic(|| {
        shared.links.lock().unwrap().insert(
            link_id,
            LinkEntry {
                link: link.clone(),
                kind: LinkKind::Reliable { packets: pkt_tx },
                iface,
                direction,
                remote,
                liveness,
                lost: Arc::clone(&lost),
            },
        );
        ((), true)
    });

    let identify_link = peer.is_some().then(|| link.clone());
    let close_link = link.clone();
    let max_window = shared.reliable_max_window.load(Ordering::Relaxed);
    let decoded_frame_limit = shared.reliable_decoded_frame_limit.load(Ordering::Relaxed);
    let receive_error = Arc::new(Mutex::new(None));
    let mut pending: Vec<u8> = Vec::new();
    let mut finish_pending = false;
    let mut rc: ReliableChannel = match peer {
        Some(p) => ReliableChannel::new_with_initial_rtt_and_max_window(
            link,
            shared.identity.clone(),
            p,
            initial_rtt_ms,
            max_window,
        ),
        None => ReliableChannel::accepting_with_initial_rtt_and_max_window(
            link,
            shared.identity.clone(),
            initial_rtt_ms,
            max_window,
        ),
    };
    rc.set_decoded_frame_limit(decoded_frame_limit)
        .expect("endpoint validates the decoded frame limit");
    let driver_receive_error = Arc::clone(&receive_error);
    let drv = Arc::clone(shared);
    let registered_at = Instant::now();
    let driver_started = track_drainable(shared, async move {
        if let Some(id_link) = &identify_link {
            drv.send_on(iface, id_link.identify_packet(&drv.identity, &next_iv()));
        }
        let mut identify_sends: u32 = 1;
        let mut buf = [0u8; WRITE_CHUNK];
        let mut clock: u64 = 0;
        let mut writer_open = true;
        let mut peer_done = false;
        let mut interval = tokio::time::interval(Duration::from_millis(RELIABLE_TICK_MS));
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);

        'driver: loop {
            tokio::select! {
                maybe = pkt_rx.recv() => {
                    let Some(pkt) = maybe else { break };
                    if pkt.packet_type == PacketType::Proof {
                        rc.on_proof(&pkt, clock);
                    } else if pkt.context == CTX_CHANNEL {
                        if let Some(proof) = rc.on_data_packet(&pkt) {
                            drv.send_on(iface, proof);
                        }
                        loop {
                            let bytes = rc.read();
                            if bytes.is_empty() {
                                break;
                            }
                            if write_half.write_all(&bytes).await.is_err() {
                                break 'driver;
                            }
                        }
                        if let Some(error) = rc.receive_error() {
                            *driver_receive_error.lock().unwrap() = Some(error.into());
                            drv.send_on(iface, close_link.close_packet(&next_iv()));
                            break 'driver;
                        }
                        if !peer_done && rc.recv_finished() {
                            let _ = write_half.shutdown().await;
                            peer_done = true;
                        }
                    } else if pkt.context == CTX_LINKIDENTIFY {
                        if rc.on_identify(&pkt)
                            && let Some(identity) = rc.peer().copied()
                        {
                            let present = drv.write_diagnostic(|| {
                                let mut links = drv.links.lock().unwrap();
                                let Some(entry) = links.get_mut(&link_id) else {
                                    return (false, false);
                                };
                                let changed = if entry.remote.identity == Some(identity) {
                                    false
                                } else {
                                    entry.remote.identity = Some(identity);
                                    true
                                };
                                (true, changed)
                            });
                            if !present {
                                break;
                            }
                        }
                    } else if pkt.context == link::CTX_LRRTT {
                        let measured = registered_at.elapsed().as_millis();
                        rc.on_rtt_packet(&pkt, u64::try_from(measured).unwrap_or(u64::MAX));
                    } else if pkt.context == CTX_LINKCLOSE
                        && close_link.receive(&pkt) == Some(Inbound::Close)
                    {
                        let _ = write_half.shutdown().await;
                        break;
                    }
                }
                res = read_half.read(&mut buf), if writer_open && pending.is_empty() => {
                    match res {
                        Ok(0) | Err(_) => {
                            finish_pending = true;
                            writer_open = false;
                        }
                        Ok(n) => {
                            let accepted = rc.write(&buf[..n]);
                            if accepted < n {
                                pending.extend_from_slice(&buf[accepted..n]);
                            }
                        }
                    }
                }
                _ = interval.tick() => {
                    clock += RELIABLE_TICK_MS;
                    if let Some(id_link) = &identify_link
                        && identify_sends < IDENTIFY_MAX_SENDS
                    {
                        drv.send_on(iface, id_link.identify_packet(&drv.identity, &next_iv()));
                        identify_sends += 1;
                    }
                }
            }

            if !pending.is_empty() {
                let accepted = rc.write(&pending);
                pending.drain(..accepted);
            }
            if finish_pending && pending.is_empty() && rc.finish() {
                finish_pending = false;
            }

            for pkt in rc.poll_transmit(clock, next_iv) {
                drv.send_on(iface, pkt);
            }
            if rc.channel_error().is_some() {
                *driver_receive_error.lock().unwrap() = Some(StreamFault::Unacknowledged);
                drv.send_on(iface, close_link.close_packet(&next_iv()));
                break;
            }

            if !writer_open && pending.is_empty() && !finish_pending && peer_done && rc.send_idle()
            {
                drv.send_on(iface, close_link.close_packet(&next_iv()));
                break;
            }
        }
        drv.remove_link(link_id);
    });

    if !driver_started {
        shared.remove_link(link_id);
        return None;
    }

    Some(LinkStream {
        inner: mine,
        receive_error: Some(receive_error),
        lost,
        link_id,
        iface,
    })
}
