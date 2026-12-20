use alloc::borrow::Cow;
use alloc::vec::Vec;
use core::ops::Range;

use super::sender::outgoing;
use super::{ResourceSender, Timing};
use crate::link::Link;
use crate::packet::Packet;
use crate::resource::{
    DEFAULT_MAX_DECOMPRESSED_SIZE, MAX_SEGMENT_SIZE, RANDOM_HASH_LEN, pack_metadata,
};
use crate::token::IV_LEN;
use crate::{Error, Result};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResourceKind {
    Data,
    Request([u8; 16]),
    Response([u8; 16]),
}

pub fn segment_count(total_size: usize) -> usize {
    total_size.saturating_sub(1) / MAX_SEGMENT_SIZE + 1
}

struct Plan<D> {
    link: Link,
    data: Option<D>,
    len: usize,
    metadata: Option<Vec<u8>>,
    kind: ResourceKind,
    compress: bool,
    segments: usize,
    original_hash: [u8; 32],
    timing: Timing,
}

impl<D: AsRef<[u8]>> Plan<D> {
    fn framed_metadata_len(&self) -> usize {
        self.metadata.as_ref().map_or(0, Vec::len)
    }

    fn total_size(&self) -> usize {
        self.len + self.framed_metadata_len()
    }

    fn range(&self, index: usize) -> Range<usize> {
        let len = self.len;
        let first = MAX_SEGMENT_SIZE.saturating_sub(self.framed_metadata_len());
        let (start, end) = match index {
            1 if self.segments == 1 => (0, len),
            1 => (0, first),
            _ => {
                let start = first + (index - 2) * MAX_SEGMENT_SIZE;
                (start, start + MAX_SEGMENT_SIZE)
            }
        };
        start.min(len)..end.min(len)
    }

    fn segment(
        &mut self,
        index: usize,
        random_hash: [u8; RANDOM_HASH_LEN],
        iv: &[u8; IV_LEN],
    ) -> ResourceSender {
        let data = self.data.as_ref().expect("held until the last segment");
        let slice = &data.as_ref()[self.range(index)];
        let bytes = match (&self.metadata, index) {
            (Some(metadata), 1) => Cow::Owned([metadata.as_slice(), slice].concat()),
            _ => Cow::Borrowed(slice),
        };
        let mut out = outgoing(&self.link, &bytes, random_hash, iv, self.compress).with_segment(
            index as i64,
            self.segments as i64,
            self.total_size() as u64,
            self.original_hash,
        );
        out = match self.kind {
            ResourceKind::Data => out,
            ResourceKind::Request(id) => out.with_request(id),
            ResourceKind::Response(id) => out.with_request_id(id),
        };
        if self.metadata.is_some() {
            out = out.with_metadata();
        }
        if index == self.segments {
            self.data = None;
        }
        ResourceSender::from_outgoing(self.link.clone(), out).with_timing(self.timing)
    }
}

pub struct SegmentedSender<D> {
    plan: Plan<D>,
    current: ResourceSender,
    index: usize,
    served_before: usize,
}

impl<D: AsRef<[u8]>> SegmentedSender<D> {
    pub fn new(
        link: Link,
        data: D,
        metadata: Option<&[u8]>,
        kind: ResourceKind,
        random_hash: [u8; RANDOM_HASH_LEN],
        iv: &[u8; IV_LEN],
    ) -> Result<Self> {
        let metadata = metadata.map(pack_metadata).transpose()?;
        let len = data.as_ref().len();
        let framed = metadata.as_ref().map_or(0, Vec::len);
        let segments = segment_count(len + framed);
        if segments > 1 && framed >= MAX_SEGMENT_SIZE {
            return Err(Error::CapacityExceeded);
        }
        let mut plan = Plan {
            link,
            data: Some(data),
            len,
            metadata,
            kind,
            compress: len <= DEFAULT_MAX_DECOMPRESSED_SIZE,
            segments,
            original_hash: [0; 32],
            timing: Timing::default(),
        };
        let current = plan.segment(1, random_hash, iv);
        plan.original_hash = current.resource_hash();
        Ok(Self {
            plan,
            current,
            index: 1,
            served_before: 0,
        })
    }

    pub fn with_timing(mut self, timing: Timing) -> Self {
        self.plan.timing = timing;
        self.current = self.current.with_timing(timing);
        self
    }

    pub fn advertise(&mut self, now: u64, iv: &[u8; IV_LEN]) -> Packet {
        self.current.advertise(now, iv)
    }

    pub fn advertisement(&self, iv: &[u8; IV_LEN]) -> Packet {
        self.current.advertisement(iv)
    }

    pub fn on_packet(
        &mut self,
        packet: &Packet,
        now: u64,
        mut iv: impl FnMut() -> [u8; IV_LEN],
    ) -> Vec<Packet> {
        let mut out = self.current.on_packet(packet, now, &mut iv);
        if self.current.is_done() && self.index < self.plan.segments {
            self.index += 1;
            self.served_before += self.current.served_parts();
            let mut random_hash = [0; RANDOM_HASH_LEN];
            random_hash.copy_from_slice(&iv()[..RANDOM_HASH_LEN]);
            self.current = self.plan.segment(self.index, random_hash, &iv());
            out.push(self.current.advertise(now, &iv()));
        }
        out
    }

    pub fn poll(&mut self, now: u64, iv: impl FnMut() -> [u8; IV_LEN]) -> Option<Packet> {
        self.current.poll(now, iv)
    }

    pub fn deadline(&self) -> Option<u64> {
        self.current.deadline()
    }

    pub fn timed_out(&self) -> bool {
        self.current.timed_out()
    }

    pub fn is_done(&self) -> bool {
        self.index == self.plan.segments && self.current.is_done()
    }

    pub fn is_canceled(&self) -> bool {
        self.current.is_canceled()
    }

    pub fn awaiting_proof(&self) -> bool {
        self.current.awaiting_proof()
    }

    pub fn cache_request(&mut self) -> Option<Packet> {
        self.current.cache_request()
    }

    pub fn cancel(&mut self, iv: &[u8; IV_LEN]) -> Option<Packet> {
        self.current.cancel(iv)
    }

    pub fn has_started(&self) -> bool {
        self.current.has_started()
    }

    pub fn served_parts(&self) -> usize {
        self.served_before + self.current.served_parts()
    }

    pub fn segment(&self) -> (usize, usize) {
        (self.index, self.plan.segments)
    }

    pub fn original_hash(&self) -> [u8; 32] {
        self.plan.original_hash
    }

    pub fn resource_hash(&self) -> [u8; 32] {
        self.current.resource_hash()
    }
}
