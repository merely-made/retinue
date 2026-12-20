use alloc::vec::Vec;

use x25519_dalek::PublicKey as XPublicKey;

use super::{
    CTX_LRPROOF, LINK_KEYS_LEN, LINK_PROOF_LEN, LINK_REQUEST_LEN, Link, LinkMode, LinkTrailer,
    TRAILER_LEN, link_id, request_trailer,
};
use crate::hash::AddressHash;
use crate::identity::{Identity, KEY_LEN, PrivateIdentity, SIGNATURE_LEN};
use crate::packet::{DestinationType, HeaderType, Packet, PacketType, Propagation};
use crate::token::DerivedKeys;
use crate::{Error, Result};

const LINK_PROOF_KEYS_LEN: usize = LINK_PROOF_LEN - TRAILER_LEN;

pub struct PendingLink {
    ephemeral: PrivateIdentity,
    peer: Identity,
    link_id: AddressHash,
    requested: LinkTrailer,
}

impl PendingLink {
    pub fn open(
        destination: AddressHash,
        peer: Identity,
        ephemeral_seed: &[u8; 64],
        requested: LinkTrailer,
    ) -> (Self, Packet) {
        let ephemeral = PrivateIdentity::from_secret_bytes(ephemeral_seed);

        let mut payload = Vec::with_capacity(LINK_REQUEST_LEN);
        payload.extend_from_slice(&ephemeral.public().to_public_bytes());
        payload.extend_from_slice(&requested.encode());

        let request = Packet {
            ifac: false,
            header_type: HeaderType::Type1,
            context_flag: false,
            propagation: Propagation::Broadcast,
            destination_type: DestinationType::Single,
            packet_type: PacketType::LinkRequest,
            hops: 0,
            transport: None,
            destination,
            context: 0,
            payload,
        };

        let link_id = link_id(&request).expect("request we just built has 64+ payload bytes");
        (
            Self {
                ephemeral,
                peer,
                link_id,
                requested,
            },
            request,
        )
    }

    pub fn link_id(&self) -> AddressHash {
        self.link_id
    }

    pub fn prove(&self, proof: &Packet) -> Result<Link> {
        if proof.packet_type != PacketType::Proof {
            return Err(Error::NotAProof);
        }
        if proof.destination != self.link_id {
            return Err(Error::LinkMismatch);
        }
        let mode = match proof.payload.len() {
            LINK_PROOF_KEYS_LEN => LinkMode::DEFAULT,
            LINK_PROOF_LEN => {
                LinkTrailer::decode(
                    proof.payload[LINK_PROOF_KEYS_LEN..]
                        .try_into()
                        .expect("len"),
                )?
                .mode
            }
            n if n < LINK_PROOF_KEYS_LEN => return Err(Error::Truncated),
            _ => return Err(Error::NotAProof),
        };
        if mode != self.requested.mode {
            return Err(Error::BadLinkMode);
        }
        #[cfg(test)]
        crate::probe::hit(crate::probe::Probe::LinkProve);

        let signature: [u8; SIGNATURE_LEN] = proof.payload[..SIGNATURE_LEN]
            .try_into()
            .expect("checked length");
        let peer_eph: [u8; KEY_LEN] = proof.payload[SIGNATURE_LEN..SIGNATURE_LEN + KEY_LEN]
            .try_into()
            .expect("checked length");
        let trailer_bytes = &proof.payload[LINK_PROOF_KEYS_LEN..];

        let mut signed = Vec::with_capacity(
            crate::hash::ADDRESS_HASH_LEN + KEY_LEN + KEY_LEN + trailer_bytes.len(),
        );
        signed.extend_from_slice(self.link_id.as_slice());
        signed.extend_from_slice(&peer_eph);
        signed.extend_from_slice(self.peer.ed25519_bytes());
        signed.extend_from_slice(trailer_bytes);

        if !self.peer.verify(&signed, &signature) {
            return Err(Error::BadSignature);
        }

        let agreed = if trailer_bytes.len() == TRAILER_LEN {
            LinkTrailer::decode(trailer_bytes.try_into().expect("len"))?
        } else {
            LinkTrailer {
                mtu: crate::packet::MTU as u32,
                ..self.requested
            }
        };
        let agreed = LinkTrailer {
            mtu: agreed.mtu.min(self.requested.mtu),
            ..agreed
        };

        let shared = self.ephemeral.diffie_hellman(&XPublicKey::from(peer_eph));
        let keys = DerivedKeys::derive(&shared, self.link_id);

        Ok(Link {
            id: self.link_id,
            keys,
            mode: agreed.mode,
            mtu: agreed.mtu,
            signer: signing_seed(&self.ephemeral),
            peer_signer: *self.peer.ed25519_bytes(),
            resource_carry: None,
        })
    }
}

pub fn accept(
    request: &Packet,
    destination: &PrivateIdentity,
    ephemeral_seed: &[u8; 64],
    offered: LinkTrailer,
) -> Result<(Link, Packet)> {
    if request.packet_type != PacketType::LinkRequest {
        return Err(Error::NotALinkRequest);
    }
    let requested = match request.payload.len() {
        LINK_KEYS_LEN => LinkMode::DEFAULT,
        LINK_REQUEST_LEN => {
            request_trailer(request)?
                .expect("67 bytes carry a trailer")
                .mode
        }
        n if n < LINK_KEYS_LEN => return Err(Error::Truncated),
        _ => return Err(Error::NotALinkRequest),
    };
    if !requested.is_enabled() || offered.mode != requested {
        return Err(Error::BadLinkMode);
    }

    let id = link_id(request)?;
    let peer_eph_x: [u8; KEY_LEN] = request.payload[..KEY_LEN]
        .try_into()
        .expect("checked length");
    let peer_signer: [u8; KEY_LEN] = request.payload[KEY_LEN..LINK_KEYS_LEN]
        .try_into()
        .expect("checked length");

    let ephemeral = PrivateIdentity::from_secret_bytes(ephemeral_seed);
    let our_eph_x = *ephemeral.public().x25519_bytes();
    let trailer = offered.encode();

    let mut signed =
        Vec::with_capacity(crate::hash::ADDRESS_HASH_LEN + KEY_LEN + KEY_LEN + TRAILER_LEN);
    signed.extend_from_slice(id.as_slice());
    signed.extend_from_slice(&our_eph_x);
    signed.extend_from_slice(destination.public().ed25519_bytes());
    signed.extend_from_slice(&trailer);
    let signature = destination.sign(&signed);

    let mut payload = Vec::with_capacity(LINK_PROOF_LEN);
    payload.extend_from_slice(&signature);
    payload.extend_from_slice(&our_eph_x);
    payload.extend_from_slice(&trailer);

    let proof = Packet {
        ifac: false,
        header_type: HeaderType::Type1,
        context_flag: false,
        propagation: Propagation::Broadcast,
        destination_type: DestinationType::Link,
        packet_type: PacketType::Proof,
        hops: 0,
        transport: None,
        destination: id,
        context: CTX_LRPROOF,
        payload,
    };

    let shared = ephemeral.diffie_hellman(&XPublicKey::from(peer_eph_x));
    let keys = DerivedKeys::derive(&shared, id);

    Ok((
        Link {
            id,
            keys,
            mode: offered.mode,
            mtu: offered.mtu,
            signer: signing_seed(destination),
            peer_signer,
            resource_carry: None,
        },
        proof,
    ))
}

pub(super) fn signing_seed(identity: &PrivateIdentity) -> [u8; KEY_LEN] {
    identity.to_secret_bytes()[KEY_LEN..]
        .try_into()
        .expect("the Ed25519 half of 64 bytes is 32")
}

pub fn request_stamp_valid(request: &Packet, cost: crate::stamp::StampCost) -> bool {
    if request.packet_type != PacketType::LinkRequest
        || !matches!(request.payload.len(), LINK_KEYS_LEN | LINK_REQUEST_LEN)
    {
        return false;
    }
    let mut material = [0; 48];
    material[..16].copy_from_slice(request.destination.as_slice());
    material[16..].copy_from_slice(&request.payload[32..64]);
    crate::stamp::detached_valid(&material, &request.payload[..32], cost)
}
