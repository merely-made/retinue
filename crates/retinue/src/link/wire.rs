use alloc::vec::Vec;

use crate::hash::{ADDRESS_HASH_LEN, AddressHash};
use crate::identity::{Identity, KEY_LEN, SIGNATURE_LEN};
use crate::packet::{DestinationType, HeaderType, Packet, PacketType, Propagation};
use crate::{Error, Result};

pub const TRAILER_LEN: usize = 3;

pub const LINK_KEYS_LEN: usize = 64;

pub const LINK_REQUEST_LEN: usize = LINK_KEYS_LEN + TRAILER_LEN;

pub const LINK_PROOF_LEN: usize = SIGNATURE_LEN + KEY_LEN + TRAILER_LEN;

pub const CTX_LRPROOF: u8 = 0xff;

pub const CTX_CHANNEL: u8 = 0x0e;

pub const CTX_LINKIDENTIFY: u8 = 0xfb;

pub const CTX_LRRTT: u8 = 0xfe;

pub const CTX_KEEPALIVE: u8 = 0xfa;

pub const CTX_LINKCLOSE: u8 = 0xfc;

pub const CTX_REQUEST: u8 = 0x09;

pub const CTX_RESPONSE: u8 = 0x0a;

pub const CTX_RESOURCE: u8 = 0x01;
pub const CTX_RESOURCE_ADV: u8 = 0x02;
pub const CTX_RESOURCE_REQ: u8 = 0x03;
pub const CTX_RESOURCE_HMU: u8 = 0x04;
pub const CTX_RESOURCE_PRF: u8 = 0x05;
pub const CTX_RESOURCE_ICL: u8 = 0x06;
pub const CTX_RESOURCE_RCL: u8 = 0x07;
pub const CTX_CACHE_REQUEST: u8 = 0x08;

pub const KEEPALIVE_REQUEST: u8 = 0xff;
pub const KEEPALIVE_RESPONSE: u8 = 0xfe;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LinkMode {
    Aes128Cbc,
    Aes256Cbc,
}

impl LinkMode {
    pub const DEFAULT: Self = Self::Aes256Cbc;

    pub const fn is_enabled(self) -> bool {
        matches!(self, Self::Aes256Cbc)
    }

    fn from_bits(bits: u8) -> Result<Self> {
        match bits {
            0 => Ok(Self::Aes128Cbc),
            1 => Ok(Self::Aes256Cbc),
            _ => Err(Error::BadLinkMode),
        }
    }

    fn to_bits(self) -> u32 {
        match self {
            Self::Aes128Cbc => 0,
            Self::Aes256Cbc => 1,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LinkTrailer {
    pub mode: LinkMode,
    pub mtu: u32,
}

pub const MAX_MTU: u32 = (1 << 21) - 1;

impl LinkTrailer {
    pub fn decode(bytes: &[u8; TRAILER_LEN]) -> Result<Self> {
        let raw = u32::from(bytes[0]) << 16 | u32::from(bytes[1]) << 8 | u32::from(bytes[2]);
        Ok(Self {
            mode: LinkMode::from_bits((raw >> 21) as u8)?,
            mtu: raw & MAX_MTU,
        })
    }

    pub fn encode(&self) -> [u8; TRAILER_LEN] {
        let raw = (self.mode.to_bits() << 21) | (self.mtu & MAX_MTU);
        [(raw >> 16) as u8, (raw >> 8) as u8, raw as u8]
    }
}

pub fn link_id(request: &Packet) -> Result<AddressHash> {
    if request.payload.len() < LINK_KEYS_LEN {
        return Err(Error::Truncated);
    }

    let mut buf = Vec::with_capacity(1 + 16 + 1 + LINK_KEYS_LEN);
    buf.push(request.encode()[0] & 0x0F);
    buf.extend_from_slice(request.destination.as_slice());
    buf.push(request.context);
    buf.extend_from_slice(&request.payload[..LINK_KEYS_LEN]);

    Ok(AddressHash::of(&buf))
}

pub fn request_trailer(request: &Packet) -> Result<Option<LinkTrailer>> {
    match request.payload.get(LINK_KEYS_LEN..) {
        Some(bytes) if bytes.len() == TRAILER_LEN => {
            LinkTrailer::decode(bytes.try_into().expect("checked length")).map(Some)
        }
        _ => Ok(None),
    }
}

pub fn strip_request_mtu(request: &mut Packet) {
    if request.payload.len() == LINK_KEYS_LEN + TRAILER_LEN {
        request.payload.truncate(LINK_KEYS_LEN);
    }
}

pub fn clamp_request_mtu(request: &mut Packet, limit: u32) -> Result<()> {
    let Some(bytes) = request
        .payload
        .get_mut(LINK_KEYS_LEN..)
        .and_then(|bytes| <&mut [u8; TRAILER_LEN]>::try_from(bytes).ok())
    else {
        return Ok(());
    };
    let signalled =
        (u32::from(bytes[0]) << 16 | u32::from(bytes[1]) << 8 | u32::from(bytes[2])) & MAX_MTU;
    if signalled > limit {
        let trailer = LinkTrailer::decode(bytes)?;
        *bytes = LinkTrailer {
            mtu: limit,
            ..trailer
        }
        .encode();
    }
    Ok(())
}

pub fn proof_is_signed_by(proof: &Packet, destination: &Identity) -> bool {
    let payload = &proof.payload;
    if proof.packet_type != PacketType::Proof
        || proof.context != CTX_LRPROOF
        || !matches!(payload.len(), n if n == LINK_PROOF_LEN || n == LINK_PROOF_LEN - TRAILER_LEN)
    {
        return false;
    }
    let (signature, rest) = payload.split_at(SIGNATURE_LEN);
    let (peer_eph, trailer) = rest.split_at(KEY_LEN);
    let mut signed = Vec::with_capacity(ADDRESS_HASH_LEN + 2 * KEY_LEN + TRAILER_LEN);
    signed.extend_from_slice(proof.destination.as_slice());
    signed.extend_from_slice(peer_eph);
    signed.extend_from_slice(destination.ed25519_bytes());
    signed.extend_from_slice(trailer);
    destination.verify(&signed, signature.try_into().expect("split length"))
}

pub(super) fn link_packet(context: u8, link_id: AddressHash, payload: Vec<u8>) -> Packet {
    Packet {
        ifac: false,
        header_type: HeaderType::Type1,
        context_flag: false,
        propagation: Propagation::Broadcast,
        destination_type: DestinationType::Link,
        packet_type: PacketType::Data,
        hops: 0,
        transport: None,
        destination: link_id,
        context,
        payload,
    }
}
