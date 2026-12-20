use alloc::vec;
use alloc::vec::Vec;

use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};

use super::proof::{explicit_proof_packet, identify_signed_message, split_data_proof};
use super::wire::link_packet;
use super::{
    CTX_KEEPALIVE, CTX_LINKCLOSE, CTX_LINKIDENTIFY, CTX_LRRTT, CTX_REQUEST, CTX_RESOURCE_PRF,
    CTX_RESPONSE, KEEPALIVE_REQUEST, KEEPALIVE_RESPONSE, LINK_IDENTIFY_LEN, LinkMode,
    data_proof_packet, read_data_proof,
};
use crate::Result;
use crate::hash::AddressHash;
use crate::identity::{IDENTITY_LEN, Identity, KEY_LEN, PrivateIdentity, SIGNATURE_LEN};
use crate::packet::{DestinationType, HeaderType, Packet, PacketType, Propagation};
use crate::resource_transfer::WindowCarry;
use crate::token::{DerivedKeys, IV_LEN};

#[derive(Debug, PartialEq, Eq)]
pub enum Inbound {
    Data(Vec<u8>),
    Rtt,
    KeepAliveRequest,
    KeepAliveResponse,
    Close,
    Request(Vec<u8>),
    Response(Vec<u8>),
    Unknown,
}

#[derive(Clone)]
pub struct Link {
    pub(super) id: AddressHash,
    pub(super) keys: DerivedKeys,
    pub(super) mode: LinkMode,
    pub(super) mtu: u32,
    pub(super) signer: [u8; KEY_LEN],
    pub(super) peer_signer: [u8; KEY_LEN],
    pub(super) resource_carry: Option<WindowCarry>,
}

impl Link {
    pub fn id(&self) -> AddressHash {
        self.id
    }

    pub fn mode(&self) -> LinkMode {
        self.mode
    }

    pub fn mtu(&self) -> u32 {
        self.mtu
    }

    pub fn resource_carry(&self) -> Option<WindowCarry> {
        self.resource_carry
    }

    pub fn set_resource_carry(&mut self, carry: WindowCarry) {
        self.resource_carry = Some(carry);
    }

    pub fn data_packet(&self, plaintext: &[u8], iv: &[u8; IV_LEN]) -> Packet {
        link_packet(0x00, self.id, self.keys.encrypt(plaintext, iv))
    }

    pub fn decrypt(&self, packet: &Packet) -> Result<Vec<u8>> {
        self.keys.decrypt(&packet.payload)
    }

    pub fn seal(&self, plaintext: &[u8], iv: &[u8; IV_LEN]) -> Vec<u8> {
        self.keys.encrypt(plaintext, iv)
    }

    pub fn seal_owned(&self, plaintext: Vec<u8>, iv: &[u8; IV_LEN]) -> Vec<u8> {
        self.keys.encrypt_owned(plaintext, iv)
    }

    pub fn open(&self, token: &[u8]) -> Result<Vec<u8>> {
        self.keys.decrypt(token)
    }

    pub fn open_owned(&self, token: Vec<u8>) -> Result<Vec<u8>> {
        self.keys.decrypt_owned(token)
    }

    pub fn framed_packet(&self, context: u8, payload: Vec<u8>) -> Packet {
        link_packet(context, self.id, payload)
    }

    pub fn sealed_packet(&self, context: u8, plaintext: &[u8], iv: &[u8; IV_LEN]) -> Packet {
        link_packet(context, self.id, self.keys.encrypt(plaintext, iv))
    }

    pub fn resource_proof_packet(&self, resource_hash: &[u8; 32], proof: &[u8; 32]) -> Packet {
        let mut payload = Vec::with_capacity(64);
        payload.extend_from_slice(resource_hash);
        payload.extend_from_slice(proof);
        Packet {
            ifac: false,
            header_type: HeaderType::Type1,
            context_flag: false,
            propagation: Propagation::Broadcast,
            destination_type: DestinationType::Link,
            packet_type: PacketType::Proof,
            hops: 0,
            transport: None,
            destination: self.id,
            context: CTX_RESOURCE_PRF,
            payload,
        }
    }

    pub fn prove_packet(&self, proven: &Packet) -> Packet {
        let hash = proven.full_hash();
        let signature = SigningKey::from_bytes(&self.signer).sign(&hash).to_bytes();
        explicit_proof_packet(self.id, &hash, &signature)
    }

    pub fn validate_proof(&self, proof: &Packet) -> Option<[u8; 32]> {
        let (full_hash, signature) = split_data_proof(self.id, proof)?;
        let key = VerifyingKey::from_bytes(&self.peer_signer).ok()?;
        key.verify_strict(&full_hash, &Signature::from_bytes(&signature))
            .is_ok()
            .then_some(full_hash)
    }

    pub fn data_proof(&self, proven: &Packet, prover: &PrivateIdentity) -> Packet {
        data_proof_packet(self.id, &proven.full_hash(), prover)
    }

    pub fn verify_data_proof(&self, proof: &Packet, peer: &Identity) -> Option<[u8; 32]> {
        read_data_proof(self.id, proof, peer)
    }

    pub fn identify_packet(&self, me: &PrivateIdentity, iv: &[u8; IV_LEN]) -> Packet {
        let public = me.public().to_public_bytes();
        let signature = me.sign(&identify_signed_message(self.id, &public));
        let mut plaintext = Vec::with_capacity(LINK_IDENTIFY_LEN);
        plaintext.extend_from_slice(&public);
        plaintext.extend_from_slice(&signature);
        self.sealed_packet(CTX_LINKIDENTIFY, &plaintext, iv)
    }

    pub fn read_identify(&self, packet: &Packet) -> Option<Identity> {
        if packet.context != CTX_LINKIDENTIFY {
            return None;
        }
        let plaintext = self.decrypt(packet).ok()?;
        if plaintext.len() != LINK_IDENTIFY_LEN {
            return None;
        }
        let public: [u8; IDENTITY_LEN] = plaintext[..IDENTITY_LEN].try_into().ok()?;
        let signature: [u8; SIGNATURE_LEN] = plaintext[IDENTITY_LEN..].try_into().ok()?;
        let peer = Identity::from_public_bytes(&public).ok()?;
        peer.verify(&identify_signed_message(self.id, &public), &signature)
            .then_some(peer)
    }

    pub fn receive(&self, packet: &Packet) -> Option<Inbound> {
        if packet.destination != self.id {
            return None;
        }
        Some(match packet.context {
            0x00 => match self.decrypt(packet) {
                Ok(data) => Inbound::Data(data),
                Err(_) => Inbound::Unknown,
            },
            CTX_LRRTT => Inbound::Rtt,
            CTX_REQUEST => match self.decrypt(packet) {
                Ok(data) => Inbound::Request(data),
                Err(_) => Inbound::Unknown,
            },
            CTX_RESPONSE => match self.decrypt(packet) {
                Ok(data) => Inbound::Response(data),
                Err(_) => Inbound::Unknown,
            },
            CTX_KEEPALIVE => match packet.payload.first().copied() {
                Some(KEEPALIVE_REQUEST) => Inbound::KeepAliveRequest,
                Some(KEEPALIVE_RESPONSE) => Inbound::KeepAliveResponse,
                _ => Inbound::Unknown,
            },
            CTX_LINKCLOSE => match self.decrypt(packet) {
                Ok(data) if data == self.id.as_slice() => Inbound::Close,
                _ => Inbound::Unknown,
            },
            _ => Inbound::Unknown,
        })
    }

    pub fn rtt_packet(&self, rtt_seconds: f32, iv: &[u8; IV_LEN]) -> Packet {
        let mut plain = Vec::with_capacity(9);
        plain.push(0xcb);
        plain.extend_from_slice(&f64::from(rtt_seconds).to_be_bytes());
        link_packet(CTX_LRRTT, self.id, self.keys.encrypt(&plain, iv))
    }

    pub fn request_packet(&self, packed: &[u8], iv: &[u8; IV_LEN]) -> Packet {
        link_packet(CTX_REQUEST, self.id, self.keys.encrypt(packed, iv))
    }

    pub fn response_packet(&self, packed: &[u8], iv: &[u8; IV_LEN]) -> Packet {
        link_packet(CTX_RESPONSE, self.id, self.keys.encrypt(packed, iv))
    }

    pub fn keepalive_packet(&self, sentinel: u8) -> Packet {
        link_packet(CTX_KEEPALIVE, self.id, vec![sentinel])
    }

    pub fn close_packet(&self, iv: &[u8; IV_LEN]) -> Packet {
        link_packet(
            CTX_LINKCLOSE,
            self.id,
            self.keys.encrypt(self.id.as_slice(), iv),
        )
    }
}
