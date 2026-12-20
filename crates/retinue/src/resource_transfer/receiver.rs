use alloc::boxed::Box;
use alloc::vec;
use alloc::vec::Vec;

use super::AcceptHook;
use super::cancel::{cancel_packet, names_resource};
use super::timing::{MAX_RETRIES, Timing};
use super::window::Window;
use crate::Error;
use crate::link::{
    CTX_RESOURCE, CTX_RESOURCE_ADV, CTX_RESOURCE_HMU, CTX_RESOURCE_ICL, CTX_RESOURCE_RCL,
    CTX_RESOURCE_REQ, Link,
};
use crate::packet::Packet;
#[cfg(not(feature = "compression"))]
use crate::resource::FLAG_COMPRESSED;
use crate::resource::{
    Advertisement, DEFAULT_MAX_DECOMPRESSED_SIZE, FLAG_RESPONSE, Incoming, WINDOW_MAX, parse_hmu,
    split_metadata,
};
use crate::token::IV_LEN;

pub struct ResourceReceiver {
    pub(super) link: Link,
    inc: Option<Incoming>,
    data: Option<Vec<u8>>,
    metadata: Option<Vec<u8>>,
    proved: Option<([u8; 32], [u8; 32])>,
    canceled: bool,
    request_window: usize,
    max_parts: usize,
    max_decompressed: usize,
    max_data_size: Option<usize>,
    max_transfer_size: Option<usize>,
    accept: Option<AcceptHook>,
    failure: Option<Error>,
    outstanding: usize,
    response_request_id: Option<[u8; 16]>,
    window: Window,
    timing: Timing,
    last_activity: u64,
    retries_left: u8,
    waiting_for_hmu: bool,
    segmented: bool,
}

impl ResourceReceiver {
    pub fn new(link: Link) -> Self {
        Self::with_request_window(link, WINDOW_MAX)
    }

    pub fn with_request_window(link: Link, request_window: usize) -> Self {
        Self::with_limits(link, request_window, crate::resource::DEFAULT_MAX_PARTS)
    }

    pub fn with_limits(link: Link, request_window: usize, max_parts: usize) -> Self {
        let window = Window::new(request_window, link.resource_carry());
        Self {
            link,
            inc: None,
            data: None,
            metadata: None,
            proved: None,
            canceled: false,
            request_window: request_window.clamp(1, WINDOW_MAX),
            max_parts: max_parts.max(1),
            max_decompressed: DEFAULT_MAX_DECOMPRESSED_SIZE,
            max_data_size: None,
            max_transfer_size: None,
            accept: None,
            failure: None,
            outstanding: 0,
            response_request_id: None,
            window,
            timing: Timing::default(),
            last_activity: 0,
            retries_left: MAX_RETRIES,
            waiting_for_hmu: false,
            segmented: false,
        }
    }

    pub fn with_timing(mut self, timing: Timing) -> Self {
        self.timing = timing;
        self
    }

    pub fn with_max_decompressed_size(mut self, max_decompressed: usize) -> Self {
        self.max_decompressed = max_decompressed;
        self
    }

    pub fn with_max_data_size(mut self, max_data_size: usize) -> Self {
        self.max_data_size = Some(max_data_size);
        self.max_decompressed = self.max_decompressed.min(max_data_size);
        self
    }

    pub fn with_max_transfer_size(mut self, max_transfer_size: usize) -> Self {
        self.max_transfer_size = Some(max_transfer_size);
        self
    }

    pub fn with_accept(
        mut self,
        accept: impl Fn(&Advertisement) -> bool + Send + Sync + 'static,
    ) -> Self {
        self.accept = Some(Box::new(accept));
        self
    }

    pub(super) fn allow_segments(mut self) -> Self {
        self.segmented = true;
        self
    }

    pub(super) fn with_carry(mut self, carry: super::WindowCarry) -> Self {
        self.window = Window::new(self.request_window, Some(carry));
        self
    }

    pub(super) fn cap_decompressed(mut self, max: usize) -> Self {
        self.max_decompressed = self.max_decompressed.min(max);
        self
    }

    pub fn max_parts(&self) -> usize {
        self.max_parts
    }

    pub fn failure(&self) -> Option<Error> {
        self.failure
    }

    pub fn on_packet(
        &mut self,
        packet: &Packet,
        now: u64,
        mut iv: impl FnMut() -> [u8; IV_LEN],
    ) -> Vec<Packet> {
        if (self.failure.is_some() || self.canceled) && packet.context != CTX_RESOURCE_ADV {
            return vec![];
        }
        match packet.context {
            CTX_RESOURCE_ADV => self.on_advertisement(packet, now, &mut iv),
            CTX_RESOURCE => {
                if self.is_complete() {
                    return vec![];
                }
                let Some(inc) = self.inc.as_mut() else {
                    return vec![];
                };
                self.last_activity = now;
                self.retries_left = MAX_RETRIES;
                self.window.on_part(
                    now,
                    self.timing.rtt,
                    packet.encoded_len(),
                    packet.payload.len(),
                );
                if !inc.accept_part(&packet.payload) {
                    return vec![];
                }
                self.outstanding = self.outstanding.saturating_sub(1);
                if inc.is_complete() {
                    self.finish(&mut iv)
                } else if self.outstanding == 0 {
                    self.window.on_round(now);
                    self.request_next(now, &mut iv)
                } else {
                    vec![]
                }
            }
            CTX_RESOURCE_HMU => {
                if !self.waiting_for_hmu {
                    return vec![];
                }
                let Ok(plain) = self.link.decrypt(packet) else {
                    return vec![];
                };
                let Ok(hmu) = parse_hmu(&plain) else {
                    return vec![];
                };
                let Some(inc) = self
                    .inc
                    .as_mut()
                    .filter(|inc| inc.resource_hash() == hmu.resource_hash)
                else {
                    return vec![];
                };
                inc.ingest_hmu(&hmu);
                self.last_activity = now;
                self.retries_left = MAX_RETRIES;
                self.waiting_for_hmu = false;
                self.request_next(now, &mut iv)
            }
            CTX_RESOURCE_ICL => {
                if !self.is_complete()
                    && let Some(inc) = self.inc.as_ref()
                    && names_resource(&self.link, packet, &inc.resource_hash())
                {
                    self.canceled = true;
                    self.inc = None;
                }
                vec![]
            }
            _ => vec![],
        }
    }

    fn on_advertisement(
        &mut self,
        packet: &Packet,
        now: u64,
        iv: &mut impl FnMut() -> [u8; IV_LEN],
    ) -> Vec<Packet> {
        let Ok(plain) = self.link.decrypt(packet) else {
            return vec![];
        };
        let Ok(adv) = Advertisement::parse(&plain) else {
            return vec![];
        };
        if adv.resource_hash.len() != 32 {
            return vec![];
        }
        if self.failure.is_some() || self.canceled {
            return vec![self.cancel_packet(&adv.resource_hash, iv)];
        }
        let is_new = self
            .inc
            .as_ref()
            .is_none_or(|current| current.resource_hash()[..] != adv.resource_hash[..]);
        if !is_new {
            return self.proof_packet().into_iter().collect();
        }
        let response_request_id = if adv.flags & FLAG_RESPONSE != 0 {
            let Some(request_id) = adv.q.as_deref() else {
                return vec![];
            };
            let Ok(request_id) = <[u8; 16]>::try_from(request_id) else {
                return vec![];
            };
            Some(request_id)
        } else {
            None
        };
        let incoming = match self.admit(&adv) {
            Ok(incoming) => incoming,
            Err(Error::BadRequest) => return vec![],
            Err(refusal) => {
                if self.inc.is_none() {
                    self.failure = Some(refusal);
                }
                return vec![self.cancel_packet(&adv.resource_hash, iv)];
            }
        };
        if self.inc.is_some() {
            self.window = Window::new(self.request_window, Some(self.carry()));
        }
        self.inc = Some(incoming);
        self.outstanding = 0;
        self.retries_left = MAX_RETRIES;
        self.waiting_for_hmu = false;
        self.response_request_id = response_request_id;
        self.request_next(now, iv)
    }

    fn admit(&self, adv: &Advertisement) -> Result<Incoming, Error> {
        if self
            .max_transfer_size
            .is_some_and(|max| adv.transfer_size > max as u64)
        {
            return Err(Error::CapacityExceeded);
        }
        if adv.l > 1 && !self.segmented {
            return Err(Error::MultiSegmentResource);
        }
        #[cfg(not(feature = "compression"))]
        if adv.flags & FLAG_COMPRESSED != 0 {
            return Err(Error::Unsupported);
        }
        if self
            .max_data_size
            .is_some_and(|max| adv.data_size > max as u64)
        {
            return Err(Error::CapacityExceeded);
        }
        let incoming = Incoming::new_with_max_parts(adv, self.max_parts)?;
        if self.accept.as_ref().is_some_and(|accept| !accept(adv)) {
            return Err(Error::ResourceRejected);
        }
        Ok(incoming.with_window(self.request_window))
    }

    pub fn poll(&mut self, now: u64, mut iv: impl FnMut() -> [u8; IV_LEN]) -> Vec<Packet> {
        if self.deadline().is_none_or(|deadline| now < deadline) {
            return vec![];
        }
        if self.retries_left == 0 {
            let hash = self
                .inc
                .take()
                .expect("a deadline implies a transfer")
                .resource_hash();
            self.failure = Some(Error::ResourceTimedOut);
            return vec![self.cancel_packet(&hash, &mut iv)];
        }
        self.retries_left -= 1;
        self.window.on_timeout();
        self.waiting_for_hmu = false;
        self.request_next(now, &mut iv)
    }

    pub fn deadline(&self) -> Option<u64> {
        if self.failure.is_some() || self.canceled || self.proved.is_some() {
            return None;
        }
        self.inc.as_ref()?;
        let part_size = (self.link.mtu() as usize)
            .saturating_sub(crate::packet::HEADER_MIN_LEN)
            .max(1);
        let wait = self.timing.part_wait(
            &self.window,
            part_size,
            self.outstanding,
            self.waiting_for_hmu,
            MAX_RETRIES - self.retries_left,
        );
        Some(self.last_activity.saturating_add(wait))
    }

    pub fn window(&self) -> usize {
        self.window.size()
    }

    pub fn window_max(&self) -> usize {
        self.window.max()
    }

    pub fn carry(&self) -> super::WindowCarry {
        self.window.carry(self.timing.rtt)
    }

    pub fn cancel(&mut self, iv: &[u8; IV_LEN]) -> Option<Packet> {
        if self.is_complete() || self.failure.is_some() || self.canceled {
            return None;
        }
        let inc = self.inc.take()?;
        self.canceled = true;
        Some(cancel_packet(
            &self.link,
            CTX_RESOURCE_RCL,
            &inc.resource_hash(),
            iv,
        ))
    }

    pub fn is_canceled(&self) -> bool {
        self.canceled
    }

    fn request_next(&mut self, now: u64, iv: &mut impl FnMut() -> [u8; IV_LEN]) -> Vec<Packet> {
        if self.waiting_for_hmu || self.proved.is_some() {
            return vec![];
        }
        let Some(inc) = self.inc.as_mut() else {
            return vec![];
        };
        inc.set_window(self.window.size());
        let (wanted, exhausted) = inc.next_request();
        if wanted.is_empty() && !exhausted {
            return vec![];
        }
        let packet = self.link.sealed_packet(
            CTX_RESOURCE_REQ,
            &inc.request_with(&wanted, exhausted),
            &iv(),
        );
        self.outstanding = wanted.len();
        self.waiting_for_hmu = exhausted;
        self.last_activity = now;
        self.window.on_request(now, packet.encoded_len());
        vec![packet]
    }

    fn finish(&mut self, iv: &mut impl FnMut() -> [u8; IV_LEN]) -> Vec<Packet> {
        let inc = self
            .inc
            .as_mut()
            .expect("complete implies an advertisement");
        let hash = inc.resource_hash();
        let recovered = inc
            .take_token()
            .and_then(|token| self.link.open_owned(token))
            .and_then(|decrypted| inc.recover_owned(decrypted, self.max_decompressed))
            .and_then(|mut data| {
                let proof = inc.proof(&data);
                let metadata = inc
                    .has_metadata()
                    .then(|| split_metadata(&mut data))
                    .transpose()?;
                Ok((data, metadata, proof))
            });
        match recovered {
            Ok((data, metadata, proof)) => {
                self.data = Some(data);
                self.metadata = metadata;
                self.proved = Some((hash, proof));
                vec![self.link.resource_proof_packet(&hash, &proof)]
            }
            Err(error) => {
                self.failure = Some(match error {
                    Error::DecompressionLimit | Error::Unsupported => error,
                    _ => Error::ResourceCorrupt,
                });
                self.inc = None;
                vec![self.cancel_packet(&hash, iv)]
            }
        }
    }

    pub fn proof_packet(&self) -> Option<Packet> {
        let (hash, proof) = self.proved.as_ref()?;
        Some(self.link.resource_proof_packet(hash, proof))
    }

    fn cancel_packet(&self, resource_hash: &[u8], iv: &mut impl FnMut() -> [u8; IV_LEN]) -> Packet {
        cancel_packet(&self.link, CTX_RESOURCE_RCL, resource_hash, &iv())
    }

    pub fn data(&self) -> Option<&[u8]> {
        self.data.as_deref()
    }

    pub fn metadata(&self) -> Option<&[u8]> {
        self.metadata.as_deref()
    }

    pub fn take_payload(&mut self) -> Option<(Vec<u8>, Option<Vec<u8>>)> {
        let data = self.data.take()?;
        Some((data, self.metadata.take()))
    }

    pub fn response_request_id(&self) -> Option<[u8; 16]> {
        self.response_request_id
    }

    pub fn is_complete(&self) -> bool {
        self.proved.is_some()
    }
}
