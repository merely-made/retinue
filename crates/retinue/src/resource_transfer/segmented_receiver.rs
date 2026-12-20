use alloc::boxed::Box;
use alloc::vec;
use alloc::vec::Vec;

use super::cancel::cancel_packet;
use super::{ResourceKind, ResourceReceiver, WindowCarry, segment_count};
use crate::Error;
use crate::link::{CTX_RESOURCE_ADV, CTX_RESOURCE_RCL, Link};
use crate::packet::Packet;
use crate::resource::{
    Advertisement, DEFAULT_MAX_DECOMPRESSED_SIZE, FLAG_REQUEST, FLAG_RESPONSE, MAX_SEGMENT_SIZE,
};
use crate::token::IV_LEN;

pub const DEFAULT_MAX_RESOURCE_SIZE: usize = DEFAULT_MAX_DECOMPRESSED_SIZE;

const METADATA_FRAMING: usize = 3;

type MakeReceiver = Box<dyn Fn() -> ResourceReceiver + Send + Sync>;
type OfferFilter = Box<dyn Fn(&Advertisement) -> bool + Send + Sync>;

struct Offer {
    original_hash: Vec<u8>,
    segments: usize,
    total_size: u64,
    kind: ResourceKind,
    index: usize,
}

pub struct SegmentedReceiver {
    link: Link,
    make: MakeReceiver,
    filter: Option<OfferFilter>,
    max_size: usize,
    max_encoded_size: Option<usize>,
    encoded_received: usize,
    offer: Option<Offer>,
    current: Option<ResourceReceiver>,
    segment_hash: Option<Vec<u8>>,
    data: Vec<u8>,
    metadata: Option<Vec<u8>>,
    received: u64,
    proved: usize,
    last_proof: Option<Packet>,
    complete: bool,
    delivered: bool,
    failure: Option<Error>,
    canceled: bool,
    carry: Option<WindowCarry>,
}

impl SegmentedReceiver {
    pub fn new(link: Link, make: impl Fn() -> ResourceReceiver + Send + Sync + 'static) -> Self {
        Self {
            link,
            make: Box::new(make),
            filter: None,
            max_size: DEFAULT_MAX_RESOURCE_SIZE,
            max_encoded_size: None,
            encoded_received: 0,
            offer: None,
            current: None,
            segment_hash: None,
            data: Vec::new(),
            metadata: None,
            received: 0,
            proved: 0,
            last_proof: None,
            complete: false,
            delivered: false,
            failure: None,
            canceled: false,
            carry: None,
        }
    }

    pub fn with_max_size(mut self, max_size: usize) -> Self {
        self.max_size = max_size;
        self
    }

    pub fn with_receive_limits(mut self, limits: super::ResourceReceiveLimits) -> Self {
        self.max_size = self.max_size.min(limits.max_decoded_bytes);
        self.max_encoded_size = Some(limits.max_encoded_bytes);
        self
    }

    pub fn with_filter(
        mut self,
        filter: impl Fn(&Advertisement) -> bool + Send + Sync + 'static,
    ) -> Self {
        self.filter = Some(Box::new(filter));
        self
    }

    pub fn on_packet(
        &mut self,
        packet: &Packet,
        now: u64,
        mut iv: impl FnMut() -> [u8; IV_LEN],
    ) -> Vec<Packet> {
        if packet.context == CTX_RESOURCE_ADV {
            return self.on_offer(packet, now, &mut iv);
        }
        if self.ended() {
            return vec![];
        }
        let Some(current) = self.current.as_mut() else {
            return vec![];
        };
        let replies = current.on_packet(packet, now, &mut iv);
        self.settle();
        replies
    }

    fn ended(&self) -> bool {
        self.complete || self.failure.is_some() || self.canceled
    }

    fn on_offer(
        &mut self,
        packet: &Packet,
        now: u64,
        iv: &mut impl FnMut() -> [u8; IV_LEN],
    ) -> Vec<Packet> {
        let Some(adv) = self
            .link
            .decrypt(packet)
            .ok()
            .and_then(|plain| Advertisement::parse(&plain).ok())
            .filter(|adv| adv.resource_hash.len() == 32)
        else {
            return vec![];
        };
        if self.segment_hash.as_ref() == Some(&adv.resource_hash) {
            if !self.ended()
                && let Some(current) = self.current.as_mut()
            {
                return current.on_packet(packet, now, &mut *iv);
            }
            if self.failure.is_none() && !self.canceled {
                return self.last_proof.clone().into_iter().collect();
            }
        }
        if self.complete {
            return vec![];
        }
        if self.ended() || self.current.is_some() {
            return vec![self.refusal(&adv, iv)];
        }
        let Some(kind) = kind_of(&adv) else {
            return vec![];
        };
        let index = match &self.offer {
            None => {
                if self.filter.as_ref().is_some_and(|filter| !filter(&adv)) {
                    return vec![];
                }
                if adv.data_size > self.max_size as u64 {
                    return self.fail(Error::CapacityExceeded, &adv, iv);
                }
                if !is_first_segment(&adv) {
                    return self.fail(Error::ResourceCorrupt, &adv, iv);
                }
                1
            }
            Some(offer) if adv.original_hash != offer.original_hash => {
                return vec![self.refusal(&adv, iv)];
            }
            Some(offer) => {
                let expected = adv.i == offer.index as i64
                    && adv.l == offer.segments as i64
                    && adv.data_size == offer.total_size
                    && kind == offer.kind;
                if !expected {
                    return self.fail(Error::ResourceCorrupt, &adv, iv);
                }
                offer.index
            }
        };
        let mut receiver = (self.make)();
        if let Some(max) = self.max_encoded_size {
            let remaining = max.saturating_sub(self.encoded_received);
            if adv.transfer_size > remaining as u64 {
                return self.fail(Error::CapacityExceeded, &adv, iv);
            }
            receiver = receiver.with_max_transfer_size(remaining);
        }
        if let Some(carry) = self.carry {
            receiver = receiver.with_carry(carry);
        }
        let remaining =
            (adv.data_size.min(self.max_size as u64)).saturating_sub(self.received) as usize;
        receiver = if adv.l > 1 {
            receiver
                .allow_segments()
                .cap_decompressed(remaining.min(MAX_SEGMENT_SIZE))
        } else {
            receiver.cap_decompressed(remaining)
        };
        let replies = receiver.on_packet(packet, now, &mut *iv);
        if let Some(error) = receiver.failure() {
            self.failure = Some(error);
        } else if !replies.is_empty() {
            if self.max_encoded_size.is_some() {
                self.encoded_received += adv.transfer_size as usize;
            }
            self.offer.get_or_insert(Offer {
                original_hash: adv.original_hash.clone(),
                segments: adv.l as usize,
                total_size: adv.data_size,
                kind,
                index,
            });
            self.segment_hash = Some(adv.resource_hash);
            self.current = Some(receiver);
        }
        replies
    }

    fn settle(&mut self) {
        let Some(current) = self.current.as_mut() else {
            return;
        };
        if let Some(error) = current.failure() {
            self.failure = Some(error);
            return;
        }
        if current.is_canceled() {
            self.canceled = true;
            return;
        }
        let Some((data, metadata)) = current.take_payload() else {
            return;
        };
        self.proved += 1;
        self.last_proof = current.proof_packet();
        self.carry = Some(current.carry());
        let framing = metadata.as_ref().map_or(0, |m| METADATA_FRAMING + m.len());
        let Some(received) = data
            .len()
            .checked_add(framing)
            .and_then(|length| self.received.checked_add(length as u64))
        else {
            self.failure = Some(Error::ResourceCorrupt);
            self.data = Vec::new();
            return;
        };
        let offer = self.offer.as_mut().expect("a segment implies an offer");
        if received > offer.total_size || received > self.max_size as u64 {
            self.failure = Some(Error::ResourceCorrupt);
            self.data = Vec::new();
            return;
        }
        self.received = received;
        if metadata.is_some() {
            self.metadata = metadata;
        }
        if self.data.is_empty() {
            self.data = data;
        } else {
            self.data.reserve_exact(data.len());
            self.data.extend_from_slice(&data);
        }
        let split = offer.segments > 1;
        if self.received > offer.total_size {
            self.failure = Some(Error::ResourceCorrupt);
        } else if offer.index < offer.segments {
            offer.index += 1;
            self.current = None;
        } else if split && self.received != offer.total_size {
            self.failure = Some(Error::ResourceCorrupt);
        } else {
            self.complete = true;
        }
        if self.failure.is_some() {
            self.data = Vec::new();
        }
    }

    fn fail(
        &mut self,
        error: Error,
        adv: &Advertisement,
        iv: &mut impl FnMut() -> [u8; IV_LEN],
    ) -> Vec<Packet> {
        self.failure = Some(error);
        self.current = None;
        self.data = Vec::new();
        vec![self.refusal(adv, iv)]
    }

    fn refusal(&self, adv: &Advertisement, iv: &mut impl FnMut() -> [u8; IV_LEN]) -> Packet {
        cancel_packet(&self.link, CTX_RESOURCE_RCL, &adv.resource_hash, &iv())
    }

    pub fn poll(&mut self, now: u64, iv: impl FnMut() -> [u8; IV_LEN]) -> Vec<Packet> {
        if self.ended() {
            return vec![];
        }
        let Some(current) = self.current.as_mut() else {
            return vec![];
        };
        let replies = current.poll(now, iv);
        self.settle();
        replies
    }

    pub fn deadline(&self) -> Option<u64> {
        if self.ended() {
            return None;
        }
        self.current.as_ref()?.deadline()
    }

    pub fn carry(&self) -> Option<WindowCarry> {
        self.current
            .as_ref()
            .map(ResourceReceiver::carry)
            .or(self.carry)
    }

    pub fn cancel(&mut self, iv: &[u8; IV_LEN]) -> Option<Packet> {
        if self.complete || self.failure.is_some() || self.canceled {
            return None;
        }
        self.canceled = true;
        self.data = Vec::new();
        self.current.as_mut()?.cancel(iv)
    }

    pub fn failure(&self) -> Option<Error> {
        self.failure
    }

    pub fn is_canceled(&self) -> bool {
        self.canceled
    }

    pub fn is_complete(&self) -> bool {
        self.complete
    }

    pub fn segments_proved(&self) -> usize {
        self.proved
    }

    pub fn last_proof(&self) -> Option<&Packet> {
        self.last_proof.as_ref()
    }

    pub fn proof_packet(&self) -> Option<Packet> {
        self.last_proof.clone().filter(|_| self.complete)
    }

    pub fn kind(&self) -> Option<ResourceKind> {
        self.offer.as_ref().map(|offer| offer.kind)
    }

    pub fn segment(&self) -> Option<(usize, usize)> {
        self.offer
            .as_ref()
            .map(|offer| (offer.index, offer.segments))
    }

    pub fn data(&self) -> Option<&[u8]> {
        (self.complete && !self.delivered).then_some(self.data.as_slice())
    }

    pub fn metadata(&self) -> Option<&[u8]> {
        self.metadata.as_deref().filter(|_| self.complete)
    }

    pub fn take_payload(&mut self) -> Option<(Vec<u8>, Option<Vec<u8>>)> {
        if !self.complete || self.delivered {
            return None;
        }
        self.delivered = true;
        Some((core::mem::take(&mut self.data), self.metadata.take()))
    }
}

fn kind_of(adv: &Advertisement) -> Option<ResourceKind> {
    let id = || <[u8; 16]>::try_from(adv.q.as_deref()?).ok();
    Some(if adv.flags & FLAG_REQUEST != 0 {
        ResourceKind::Request(id()?)
    } else if adv.flags & FLAG_RESPONSE != 0 {
        ResourceKind::Response(id()?)
    } else {
        ResourceKind::Data
    })
}

fn is_first_segment(adv: &Advertisement) -> bool {
    adv.i == 1
        && (adv.l == 1
            || (adv.l > 1
                && usize::try_from(adv.data_size)
                    .is_ok_and(|size| segment_count(size) as i64 == adv.l)
                && adv.original_hash == adv.resource_hash))
}
