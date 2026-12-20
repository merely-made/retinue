use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};

use crate::ifac::Ifac;
use crate::node::InterfaceMode;
use crate::packet::Packet;

use super::iface_stats::InterfaceStats;
use super::inbound_queue::{InboundTx, TrySendError};
use super::queue::{OutboundPackets, OutboundQueues, TrafficClass};

pub type InterfaceId = u32;

pub struct Interface {
    pub(super) id: InterfaceId,
    pub(super) outbound: OutboundPackets,
    pub(super) inbound: InboundTx,
    pub(super) frame_limit: Arc<AtomicUsize>,
    pub(super) ifac: Option<Ifac>,
    pub(super) dropped: Arc<AtomicU64>,
    pub(super) stats: Arc<InterfaceStats>,
}

impl Interface {
    pub fn id(&self) -> InterfaceId {
        self.id
    }

    pub fn frame_limit(&self) -> usize {
        self.frame_limit.load(Ordering::Acquire)
    }

    pub fn constrain_frame_limit(&self, max_frame_len: usize) {
        self.frame_limit.fetch_min(max_frame_len, Ordering::AcqRel);
    }

    pub async fn next_outbound(&mut self) -> Option<Packet> {
        self.outbound.recv().await
    }

    pub fn sink(&self) -> InterfaceSink {
        InterfaceSink {
            id: self.id,
            inbound: self.inbound.clone(),
            ifac: self.ifac.clone(),
            frame_limit: self.frame_limit.clone(),
            dropped: self.dropped.clone(),
            stats: self.stats.clone(),
        }
    }

    pub fn split(self) -> (OutboundPackets, InterfaceSink) {
        let sink = InterfaceSink {
            id: self.id,
            inbound: self.inbound,
            ifac: self.ifac,
            frame_limit: self.frame_limit,
            dropped: self.dropped,
            stats: self.stats,
        };
        (self.outbound, sink)
    }
}

#[derive(Clone)]
pub struct InterfaceSink {
    id: InterfaceId,
    inbound: InboundTx,
    ifac: Option<Ifac>,
    frame_limit: Arc<AtomicUsize>,
    dropped: Arc<AtomicU64>,
    stats: Arc<InterfaceStats>,
}

impl InterfaceSink {
    pub fn deliver(&self, pkt: Packet) -> bool {
        match self.inbound.try_send(self.id, pkt) {
            Ok(()) => true,
            Err(TrySendError::Full) => {
                self.dropped.fetch_add(1, Ordering::Relaxed);
                true
            }
            Err(TrySendError::Closed) => false,
        }
    }

    pub fn dropped(&self) -> u64 {
        self.dropped.load(Ordering::Relaxed)
    }

    pub fn deliver_frame(&self, frame: &[u8]) -> crate::Result<bool> {
        let limit = self.frame_limit.load(Ordering::Acquire);
        let packet = open_frame(frame, self.ifac.as_ref(), limit, &self.stats)?;
        Ok(self.deliver(packet))
    }
}

pub(super) fn open_frame(
    frame: &[u8],
    ifac: Option<&Ifac>,
    frame_limit: usize,
    stats: &InterfaceStats,
) -> crate::Result<Packet> {
    stats.note_rx(frame.len());
    if frame.len() <= 2 {
        stats.note_protocol_violation();
        return Err(crate::Error::Truncated);
    }
    let overhead = ifac.map_or(0, Ifac::size);
    let opened;
    let logical = match ifac {
        Some(ifac) => {
            opened = ifac.open(frame).inspect_err(|err| match err {
                crate::Error::Oversize => stats.note_protocol_violation(),
                _ => stats.note_ifac_violation(),
            })?;
            &opened[..]
        }
        None => frame,
    };
    Packet::decode_with_limit(logical, frame_limit.saturating_sub(overhead))
        .inspect_err(|_| stats.note_protocol_violation())
}

pub(super) struct Iface {
    pub(super) id: InterfaceId,
    pub(super) outbound: Arc<OutboundQueues>,
    pub(super) frame_limit: Arc<AtomicUsize>,
    pub(super) wire_overhead: usize,
    pub(super) link_mtu_ceiling: Option<u32>,
    pub(super) hw_mtu: super::mtu::HwMtu,
    pub(super) mode: InterfaceMode,
    pub(super) online: Arc<AtomicBool>,
    pub(super) unsendable: AtomicU64,
    pub(super) stats: Arc<InterfaceStats>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum QueueAdmission {
    Queued,
    Full,
    Refused,
    Offline,
    FrameLimit {
        actual: usize,
        limit: usize,
    },
}

impl Iface {
    pub(super) fn link_mtu(&self) -> u32 {
        let carried = self
            .frame_limit
            .load(Ordering::Acquire)
            .saturating_sub(self.wire_overhead);
        u32::try_from(carried.min(self.hw_mtu.mtu()))
            .unwrap_or(crate::link::MAX_MTU)
            .min(self.link_mtu_ceiling.unwrap_or(crate::link::MAX_MTU))
    }

    pub(super) fn push(&self, packet: Packet, class: TrafficClass) -> QueueAdmission {
        if !self.online.load(Ordering::Acquire) {
            return QueueAdmission::Offline;
        }
        let actual = packet.encoded_len() + self.wire_overhead;
        let limit = self.frame_limit.load(Ordering::Acquire);
        if actual > limit {
            return QueueAdmission::FrameLimit { actual, limit };
        }
        if self.outbound.push(packet, class) {
            QueueAdmission::Queued
        } else {
            QueueAdmission::Full
        }
    }
}
