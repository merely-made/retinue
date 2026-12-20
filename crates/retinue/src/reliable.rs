use alloc::vec::Vec;

use heapless::index_map::FnvIndexMap;

use crate::capacity::desktop;
use crate::channel::{Buffer, Envelope, MAX_CHUNK_LEN};
use crate::hash::AddressHash;
use crate::identity::{Identity, PrivateIdentity};
use crate::link::{CTX_CHANNEL, Link};
use crate::packet::Packet;
use crate::token::IV_LEN;

const MAX_REPORTED_RTT_MS: u64 = 60_000;

pub struct ReliableChannel<
    const SENT: usize = { desktop::SENT_HASHES },
    const WINDOW: usize = 64,
    const QUEUE: usize = 256,
    const REORDER: usize = { crate::channel::REORDER_MAX },
    const READ_BYTES: usize = 65_536,
> {
    link: Link,
    buffer: Buffer<WINDOW, QUEUE, REORDER, READ_BYTES>,
    prover: PrivateIdentity,
    peer: Option<Identity>,
    sent: FnvIndexMap<[u8; 32], u16, SENT>,
    copies: FnvIndexMap<u16, u8, SENT>,
    unrecorded: u32,
}

impl<
    const SENT: usize,
    const WINDOW: usize,
    const QUEUE: usize,
    const REORDER: usize,
    const READ_BYTES: usize,
> ReliableChannel<SENT, WINDOW, QUEUE, REORDER, READ_BYTES>
{
    pub fn new(link: Link, prover: PrivateIdentity, peer: Identity) -> Self {
        Self::build(link, prover, Some(peer), None, None)
    }

    pub fn new_with_initial_rtt(
        link: Link,
        prover: PrivateIdentity,
        peer: Identity,
        initial_rtt_ms: u64,
    ) -> Self {
        Self::build(link, prover, Some(peer), Some(initial_rtt_ms), None)
    }

    pub fn new_with_initial_rtt_and_max_window(
        link: Link,
        prover: PrivateIdentity,
        peer: Identity,
        initial_rtt_ms: u64,
        max_window: u32,
    ) -> Self {
        Self::build(
            link,
            prover,
            Some(peer),
            Some(initial_rtt_ms),
            Some(max_window),
        )
    }

    pub fn accepting(link: Link, prover: PrivateIdentity) -> Self {
        Self::build(link, prover, None, None, None)
    }

    pub fn accepting_with_initial_rtt(
        link: Link,
        prover: PrivateIdentity,
        initial_rtt_ms: u64,
    ) -> Self {
        Self::build(link, prover, None, Some(initial_rtt_ms), None)
    }

    pub fn accepting_with_initial_rtt_and_max_window(
        link: Link,
        prover: PrivateIdentity,
        initial_rtt_ms: u64,
        max_window: u32,
    ) -> Self {
        Self::build(link, prover, None, Some(initial_rtt_ms), Some(max_window))
    }

    fn build(
        link: Link,
        prover: PrivateIdentity,
        peer: Option<Identity>,
        initial_rtt_ms: Option<u64>,
        max_window: Option<u32>,
    ) -> Self {
        let token_room = (link.mtu() as usize).saturating_sub(crate::packet::HEADER_MIN_LEN);
        let cipher_room = token_room.saturating_sub(crate::token::TOKEN_OVERHEAD);
        let padded_plain = (cipher_room / 16) * 16;
        let max_chunk = padded_plain
            .saturating_sub(1)
            .saturating_sub(6 + 2)
            .clamp(1, MAX_CHUNK_LEN);
        Self {
            link,
            buffer: match (initial_rtt_ms, max_window) {
                (Some(rtt), Some(window)) => Buffer::with_policy(rtt, window, max_chunk),
                (Some(rtt), None) => {
                    Buffer::with_policy(rtt, crate::channel::WINDOW_MAX, max_chunk)
                }
                (None, _) => Buffer::with_max_chunk(max_chunk),
            },
            prover,
            peer,
            sent: FnvIndexMap::new(),
            copies: FnvIndexMap::new(),
            unrecorded: 0,
        }
    }

    pub fn on_identify(&mut self, packet: &Packet) -> bool {
        if self.peer.is_some() {
            return false;
        }
        match self.link.read_identify(packet) {
            Some(peer) if peer != *self.prover.public() => {
                self.peer = Some(peer);
                true
            }
            _ => false,
        }
    }

    pub fn peer(&self) -> Option<&Identity> {
        self.peer.as_ref()
    }

    #[must_use]
    pub fn write(&mut self, bytes: &[u8]) -> usize {
        self.buffer.write(bytes)
    }

    pub fn finish(&mut self) -> bool {
        self.buffer.finish()
    }

    pub fn poll_transmit(&mut self, now: u64, mut iv: impl FnMut() -> [u8; IV_LEN]) -> Vec<Packet> {
        let mut out = Vec::new();
        for env in self.buffer.poll_transmit(now) {
            let packet = self.link.sealed_packet(CTX_CHANNEL, &env.encode(), &iv());
            match self.sent.insert(packet.full_hash(), env.sequence) {
                Ok(None) => match self.copies.get_mut(&env.sequence) {
                    Some(copies) => *copies = copies.saturating_add(1),
                    None => {
                        let _ = self.copies.insert(env.sequence, 1);
                    }
                },
                Ok(Some(_)) => {}
                Err(_) => self.unrecorded = self.unrecorded.saturating_add(1),
            }
            out.push(packet);
        }
        if self.buffer.channel_error().is_some() {
            self.sent.clear();
            self.copies.clear();
        }
        out
    }

    pub fn on_data_packet(&mut self, packet: &Packet) -> Option<Packet> {
        let plaintext = self.link.decrypt(packet).ok()?;
        let envelope = Envelope::decode(&plaintext)?;
        if !self.buffer.handle(envelope) {
            return None;
        }
        self.buffer
            .receive_error()
            .is_none()
            .then(|| self.link.prove_packet(packet))
    }

    pub fn on_proof(&mut self, proof: &Packet, now: u64) -> bool {
        let hash = self.link.validate_proof(proof).or_else(|| {
            self.peer
                .as_ref()
                .and_then(|peer| self.link.verify_data_proof(proof, peer))
        });
        let Some(hash) = hash else {
            return false;
        };
        let Some(sequence) = self.sent.remove(&hash) else {
            return false;
        };
        if self
            .copies
            .remove(&sequence)
            .is_some_and(|copies| copies > 1)
        {
            #[cfg(test)]
            crate::probe::hit(crate::probe::Probe::ReliableSweep);
            self.sent.retain(|_, outstanding| *outstanding != sequence);
        }
        self.buffer.on_proof(sequence, now);
        true
    }

    pub fn unrecorded(&self) -> u32 {
        self.unrecorded
    }

    pub fn read(&mut self) -> Vec<u8> {
        self.buffer.read_available()
    }

    pub fn receive_error(&mut self) -> Option<crate::channel::StreamDecodeError> {
        self.buffer.receive_error()
    }

    pub fn set_decoded_frame_limit(
        &mut self,
        limit: usize,
    ) -> Result<(), crate::channel::StreamDecodeLimitError> {
        self.buffer.set_decoded_frame_limit(limit)
    }

    pub fn recv_finished(&mut self) -> bool {
        self.buffer.recv_finished()
    }

    pub fn send_idle(&self) -> bool {
        self.buffer.send_idle()
    }

    pub fn on_rtt_packet(&mut self, packet: &Packet, measured: u64) -> bool {
        let Ok(plain) = self.link.decrypt(packet) else {
            return false;
        };
        let seconds = match plain.split_first() {
            Some((0xcb, b)) => b.try_into().map(f64::from_be_bytes).ok(),
            Some((0xca, b)) => b.try_into().map(f32::from_be_bytes).ok().map(f64::from),
            _ => None,
        };
        let Some(seconds) = seconds.filter(|s| s.is_finite() && *s >= 0.0) else {
            return false;
        };
        let reported = ((seconds * 1000.0) as u64).min(MAX_REPORTED_RTT_MS);
        self.buffer.set_initial_rtt(reported.max(measured));
        true
    }

    pub fn set_max_tries(&mut self, tries: u8) {
        self.buffer.set_max_tries(tries);
    }

    pub fn channel_error(&self) -> Option<crate::channel::ChannelError> {
        self.buffer.channel_error()
    }

    pub fn window(&self) -> u32 {
        self.buffer.window()
    }

    pub fn link_id(&self) -> AddressHash {
        self.link.id()
    }
}

#[cfg(test)]
mod tests;
