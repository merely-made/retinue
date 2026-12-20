use alloc::vec::Vec;

use crate::hash::{ADDRESS_HASH_LEN, AddressHash};
use crate::identity::{IDENTITY_LEN, Identity, PrivateIdentity, SIGNATURE_LEN};
use crate::packet::{DestinationType, HeaderType, Packet, PacketType, Propagation};

pub const DATA_PROOF_LEN: usize = 32 + SIGNATURE_LEN;

pub const LINK_IDENTIFY_LEN: usize = IDENTITY_LEN + SIGNATURE_LEN;

pub(super) fn identify_signed_message(
    link_id: AddressHash,
    public: &[u8; IDENTITY_LEN],
) -> Vec<u8> {
    let mut signed = Vec::with_capacity(ADDRESS_HASH_LEN + IDENTITY_LEN);
    signed.extend_from_slice(link_id.as_slice());
    signed.extend_from_slice(public);
    signed
}

pub fn data_proof_packet(
    link_id: AddressHash,
    proven_full_hash: &[u8; 32],
    prover: &PrivateIdentity,
) -> Packet {
    explicit_proof_packet(link_id, proven_full_hash, &prover.sign(proven_full_hash))
}

pub(super) fn explicit_proof_packet(
    link_id: AddressHash,
    proven_full_hash: &[u8; 32],
    signature: &[u8; SIGNATURE_LEN],
) -> Packet {
    let mut payload = Vec::with_capacity(DATA_PROOF_LEN);
    payload.extend_from_slice(proven_full_hash);
    payload.extend_from_slice(signature);
    Packet {
        ifac: false,
        header_type: HeaderType::Type1,
        context_flag: false,
        propagation: Propagation::Broadcast,
        destination_type: DestinationType::Link,
        packet_type: PacketType::Proof,
        hops: 0,
        transport: None,
        destination: link_id,
        context: 0x00,
        payload,
    }
}

pub fn read_data_proof(link_id: AddressHash, proof: &Packet, peer: &Identity) -> Option<[u8; 32]> {
    let (full_hash, signature) = split_data_proof(link_id, proof)?;
    peer.verify(&full_hash, &signature).then_some(full_hash)
}

pub(super) fn split_data_proof(
    link_id: AddressHash,
    proof: &Packet,
) -> Option<([u8; 32], [u8; SIGNATURE_LEN])> {
    if proof.packet_type != PacketType::Proof
        || proof.destination != link_id
        || proof.payload.len() != DATA_PROOF_LEN
    {
        return None;
    }
    let full_hash: [u8; 32] = proof.payload[..32].try_into().ok()?;
    let signature: [u8; SIGNATURE_LEN] = proof.payload[32..].try_into().ok()?;
    Some((full_hash, signature))
}
