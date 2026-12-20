use alloc::vec::Vec;

use std::io;

use crate::hash::AddressHash;
use crate::identity::Identity;
use crate::link::{Inbound, Link};
use crate::packet::Packet;
use crate::request::{Request, Response};
use crate::resource::FLAG_REQUEST;
use crate::resource_transfer::{ResourceKind, ResourceReceiveLimits};

use super::entropy::next_iv;
use super::queue::TrafficClass;
use super::resource_session::{Pace, PayloadMode, ResourceSession, resource_receive_ended};
use super::stream::write_chunk_for_mtu;

#[derive(Clone, Debug, PartialEq)]
pub struct ReceivedRequest {
    pub request: Request,
    pub request_id: AddressHash,
    pub peer: Option<Identity>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReceivedRawRequest {
    pub packed: Vec<u8>,
    pub request_id: AddressHash,
    pub peer: Option<Identity>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReceivedRawResponse {
    pub packed: Vec<u8>,
    pub request_id: AddressHash,
    pub metadata: Option<Vec<u8>>,
}

impl ResourceSession {
    async fn publish_response_value(
        &mut self,
        request_id: AddressHash,
        packed_value: &[u8],
    ) -> io::Result<()> {
        let sender = self.sender(packed_value, ResourceKind::Response(*request_id.as_bytes()))?;
        self.publish_sender(sender).await
    }

    pub fn identified_peer(&self) -> Option<Identity> {
        self.identified_peer
    }

    pub async fn receive_request(&mut self) -> io::Result<ReceivedRequest> {
        let raw = self.receive_raw_request().await?;
        let request = Request::unpack(&raw.packed).map_err(|_| {
            io::Error::new(io::ErrorKind::InvalidData, "invalid byte request payload")
        })?;
        Ok(ReceivedRequest {
            request,
            request_id: raw.request_id,
            peer: raw.peer,
        })
    }

    pub async fn receive_raw_request(&mut self) -> io::Result<ReceivedRawRequest> {
        let max_request = self.max_request_size;
        let make = self.receivers(max_request, false);
        let new_receiver = move || make().with_filter(|adv| adv.flags & FLAG_REQUEST != 0);
        let mut receiver = new_receiver();
        let mut pace = Pace::new(self.config.timeout);
        let mut kept = 0;
        let mut peer = self.identified_peer;
        let received = loop {
            tokio::select! {
                maybe = self.packets.recv() => {
                    let packet = maybe.ok_or_else(|| {
                        io::Error::new(io::ErrorKind::BrokenPipe, "request link closed")
                    })?;
                    if self.responder && let Some(identity) = self.link.read_identify(&packet) {
                        peer.get_or_insert(identity);
                        continue;
                    }
                    match self.link.receive(&packet) {
                        Some(Inbound::Request(bytes))
                            if max_request.is_none_or(|max| bytes.len() <= max) =>
                        {
                            break ReceivedRawRequest {
                                packed: bytes,
                                request_id: packet.hash(),
                                peer,
                            };
                        }
                        Some(Inbound::Close) => {
                            return Err(io::Error::new(
                                io::ErrorKind::BrokenPipe,
                                "request link closed",
                            ));
                        }
                        _ => {}
                    }
                    match self.on_resource_packet(&mut receiver, &packet, &pace, &mut kept) {
                        Ok(true) => {
                            let (packed, _) = receiver
                                .take_payload()
                                .expect("a completed receiver holds its payload");
                            break ReceivedRawRequest {
                                request_id: AddressHash::of(&packed),
                                packed,
                                peer,
                            };
                        }
                        Ok(false) if receiver.segment().is_some() => pace.heard(),
                        Ok(false) => {}
                        Err(_) => {
                            receiver = new_receiver();
                            kept = 0;
                        }
                    }
                }
                _ = tokio::time::sleep_until(pace.wake(receiver.deadline())) => {
                    if pace.idle() {
                        if let Some(cancel) = receiver.cancel(&next_iv()) {
                            self.shared.send_on(self.iface, cancel);
                        }
                        return Err(io::Error::new(
                            io::ErrorKind::TimedOut,
                            "request receive timed out",
                        ));
                    }
                    for outbound in receiver.poll(pace.now(), next_iv) {
                        self.shared.send_on(self.iface, outbound);
                    }
                    if resource_receive_ended(&receiver).is_err() {
                        self.keep_carry(&receiver);
                        receiver = new_receiver();
                        kept = 0;
                    }
                }
            }
        };
        self.identified_peer = received.peer;
        if let Some(identity) = received.peer {
            self.retain_identified_peer(identity);
        }
        Ok(received)
    }

    pub fn respond(&self, request_id: AddressHash, data: Vec<u8>) {
        let response = Response::new(request_id, data);
        self.shared.send_on(
            self.iface,
            self.link.response_packet(&response.pack(), &next_iv()),
        );
    }

    pub fn respond_value(&self, request_id: AddressHash, packed_value: &[u8]) {
        let packed = Response::pack_value(request_id, packed_value);
        self.shared
            .send_on(self.iface, self.link.response_packet(&packed, &next_iv()));
    }

    pub async fn respond_auto(
        &mut self,
        request_id: AddressHash,
        data: Vec<u8>,
    ) -> io::Result<PayloadMode> {
        let packed_value = Response::pack_binary_value(&data);
        self.respond_value_auto(request_id, &packed_value).await
    }

    pub async fn respond_value_auto(
        &mut self,
        request_id: AddressHash,
        packed_value: &[u8],
    ) -> io::Result<PayloadMode> {
        let packed = Response::pack_value(request_id, packed_value);
        if packed.len() <= write_chunk_for_mtu(self.link.mtu()) {
            let packet = self.link.response_packet(&packed, &next_iv());
            if !self
                .shared
                .try_send_on_class(self.iface, packet, TrafficClass::Interactive)
            {
                return Err(io::Error::other("interface refused inline response"));
            }
            Ok(PayloadMode::Data)
        } else {
            self.publish_response_value(request_id, &packed).await?;
            Ok(PayloadMode::Resource)
        }
    }

    pub fn identify(&self) {
        self.shared.send_on(
            self.iface,
            self.link.identify_packet(&self.shared.identity, &next_iv()),
        );
    }

    pub async fn request(&mut self, request: &Request) -> io::Result<Response> {
        let raw = self.request_raw(&request.pack()).await?;
        Response::unpack(&raw.packed).map_err(|_| {
            io::Error::new(io::ErrorKind::InvalidData, "invalid byte response payload")
        })
    }

    pub async fn request_raw(&mut self, packed_request: &[u8]) -> io::Result<ReceivedRawResponse> {
        self.request_raw_with_limit(packed_request, None).await
    }

    pub async fn request_raw_with_limit(
        &mut self,
        packed_request: &[u8],
        max_response_size: Option<usize>,
    ) -> io::Result<ReceivedRawResponse> {
        self.request_raw_bounded(packed_request, max_response_size, None)
            .await
    }

    pub async fn request_raw_with_limits(
        &mut self,
        packed_request: &[u8],
        limits: ResourceReceiveLimits,
    ) -> io::Result<ReceivedRawResponse> {
        self.request_raw_bounded(packed_request, None, Some(limits))
            .await
    }

    async fn request_raw_bounded(
        &mut self,
        packed_request: &[u8],
        max_response_size: Option<usize>,
        limits: Option<ResourceReceiveLimits>,
    ) -> io::Result<ReceivedRawResponse> {
        let mut pace = Pace::new(self.config.timeout);
        let (request_id, mut sending) =
            if packed_request.len() <= write_chunk_for_mtu(self.link.mtu()) {
                let packet = self.link.request_packet(packed_request, &next_iv());
                let request_id = packet.hash();
                self.shared.send_on(self.iface, packet);
                (request_id, None)
            } else {
                let request_id = AddressHash::of(packed_request);
                let kind = ResourceKind::Request(*request_id.as_bytes());
                let mut sender = self.sender(packed_request, kind)?;
                self.shared
                    .send_on(self.iface, sender.advertise(pace.now(), &next_iv()));
                (request_id, Some(sender))
            };

        let response_receiver = self.receivers_with_limits(max_response_size, false, limits);
        let mut receiver = response_receiver();
        let mut kept = 0;
        loop {
            let deadline = receiver
                .deadline()
                .into_iter()
                .chain(sending.as_ref().and_then(|sender| sender.deadline()))
                .min();
            tokio::select! {
                maybe = self.packets.recv() => {
                    let mut packet = maybe.ok_or_else(|| {
                        io::Error::new(io::ErrorKind::BrokenPipe, "request link closed")
                    })?;
                    pace.heard();
                    if let Some(sender) = sending.as_mut() {
                        for outbound in sender.on_packet(&packet, pace.now(), next_iv) {
                            self.shared.send_on(self.iface, outbound);
                        }
                        if sender.is_canceled() {
                            return Err(io::Error::new(
                                io::ErrorKind::ConnectionAborted,
                                "request Resource refused by the responder",
                            ));
                        }
                    }
                    let inbound = receive_bounded_packet(&self.link, &mut packet, limits)?;
                    match inbound {
                        Some(Inbound::Response(bytes)) => {
                            if limits.is_some_and(|limit| bytes.len() > limit.max_decoded_bytes) {
                                return Err(io::Error::new(io::ErrorKind::InvalidData, "response exceeds decoded byte limit"));
                            }
                            let response_id = Response::request_id(&bytes).map_err(|_| {
                                io::Error::new(io::ErrorKind::InvalidData, "invalid response envelope")
                            })?;
                            if response_id == request_id {
                                let size = bytes.len().saturating_sub(1 + 2 + 16 + 2);
                                if max_response_size.is_some_and(|max| size > max) {
                                    return Err(io::Error::new(
                                        io::ErrorKind::InvalidData,
                                        "response exceeds max_response_size",
                                    ));
                                }
                                return Ok(ReceivedRawResponse {
                                    packed: bytes,
                                    request_id: response_id,
                                    metadata: None,
                                });
                            }
                        }
                        Some(Inbound::Close) => {
                            return Err(io::Error::new(
                                io::ErrorKind::BrokenPipe,
                                "request link closed",
                            ));
                        }
                        _ => {}
                    }
                    if !self.on_resource_packet(&mut receiver, &packet, &pace, &mut kept)? {
                        continue;
                    }
                    let advertised_id = match receiver.kind() {
                        Some(ResourceKind::Response(id)) => Some(AddressHash::from_bytes(id)),
                        _ => None,
                    };
                    let (packed, metadata) = receiver
                        .take_payload()
                        .expect("a completed receiver holds its payload");
                    let response_id = match (&metadata, advertised_id) {
                        (Some(_), Some(id)) => id,
                        _ => Response::request_id(&packed).map_err(|_| {
                            io::Error::new(io::ErrorKind::InvalidData, "invalid response resource")
                        })?,
                    };
                    if advertised_id.is_some_and(|id| id != response_id) {
                        return Err(io::Error::new(
                            io::ErrorKind::InvalidData,
                            "response Resource request id mismatch",
                        ));
                    }
                    if response_id == request_id {
                        return Ok(ReceivedRawResponse {
                            packed,
                            request_id: response_id,
                            metadata,
                        });
                    }
                    receiver = response_receiver();
                    kept = 0;
                }
                _ = tokio::time::sleep_until(pace.wake(deadline)) => {
                    if let Some(sender) = sending.as_mut() {
                        let packet = if pace.idle() {
                            sender.cancel(&next_iv())
                        } else {
                            sender.poll(pace.now(), next_iv)
                        };
                        if let Some(packet) = packet {
                            self.shared.send_on(self.iface, packet);
                        }
                        if sender.timed_out() {
                            return Err(io::Error::new(
                                io::ErrorKind::TimedOut,
                                "request Resource publish timed out",
                            ));
                        }
                    }
                    self.poll_receiver(&mut receiver, &pace, "response receive timed out")?;
                }
            }
        }
    }
}

fn receive_bounded_packet(
    link: &Link,
    packet: &mut Packet,
    limits: Option<ResourceReceiveLimits>,
) -> io::Result<Option<Inbound>> {
    if packet.destination != link.id()
        || packet.context != crate::link::CTX_RESPONSE
        || limits.is_none()
    {
        return Ok(link.receive(packet));
    }
    if limits.is_some_and(|limit| packet.payload.len() > limit.max_encoded_bytes) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "response exceeds encoded byte limit",
        ));
    }
    Ok(link
        .open_owned(core::mem::take(&mut packet.payload))
        .ok()
        .map(Inbound::Response))
}

#[cfg(test)]
#[path = "request_limits_tests.rs"]
mod limits_tests;
