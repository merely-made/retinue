#[allow(unused_imports)]
use alloc::vec;
#[allow(unused_imports)]
use alloc::string::ToString;

use alloc::vec::Vec;

use sha2::{Digest, Sha256};

use crate::hash::{ADDRESS_HASH_LEN, AddressHash};
use crate::{Error, Result};

pub const HEADER_MIN_LEN: usize = 2 + ADDRESS_HASH_LEN + 1;

pub const HEADER_MAX_LEN: usize = 2 + ADDRESS_HASH_LEN * 2 + 1;

pub const MAX_HOPS: u8 = 128;

pub const MTU: usize = 500;

pub const MDU: usize = 464;

pub const ENCRYPTED_MDU: usize = 383;

const _: () = assert!(MDU < MTU - HEADER_MIN_LEN);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PacketType {
    Data,
    Announce,
    LinkRequest,
    Proof,
}

impl PacketType {
    fn from_bits(bits: u8) -> Self {
        match bits & 0b11 {
            0 => Self::Data,
            1 => Self::Announce,
            2 => Self::LinkRequest,
            _ => Self::Proof,
        }
    }

    fn to_bits(self) -> u8 {
        match self {
            Self::Data => 0,
            Self::Announce => 1,
            Self::LinkRequest => 2,
            Self::Proof => 3,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DestinationType {
    Single,
    Group,
    Plain,
    Link,
}

impl DestinationType {
    fn from_bits(bits: u8) -> Self {
        match bits & 0b11 {
            0 => Self::Single,
            1 => Self::Group,
            2 => Self::Plain,
            _ => Self::Link,
        }
    }

    fn to_bits(self) -> u8 {
        match self {
            Self::Single => 0,
            Self::Group => 1,
            Self::Plain => 2,
            Self::Link => 3,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HeaderType {
    Type1,
    Type2,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Propagation {
    Broadcast,
    Transport,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Packet {
    pub ifac: bool,
    pub header_type: HeaderType,
    pub context_flag: bool,
    pub propagation: Propagation,
    pub destination_type: DestinationType,
    pub packet_type: PacketType,
    pub hops: u8,
    pub transport: Option<AddressHash>,
    pub destination: AddressHash,
    pub context: u8,
    pub payload: Vec<u8>,
}

impl Packet {
    pub fn decode(bytes: &[u8]) -> Result<Self> {
        Self::decode_with_limit(bytes, MTU)
    }

    pub fn decode_with_limit(bytes: &[u8], max: usize) -> Result<Self> {
        if bytes.len() < HEADER_MIN_LEN {
            return Err(Error::Truncated);
        }
        if bytes.len() > max {
            return Err(Error::Oversize);
        }

        let flags = bytes[0];
        let ifac = flags & 0b1000_0000 != 0;
        let header_type = if flags & 0b0100_0000 != 0 {
            HeaderType::Type2
        } else {
            HeaderType::Type1
        };
        let context_flag = flags & 0b0010_0000 != 0;
        let propagation = if flags & 0b0001_0000 != 0 {
            Propagation::Transport
        } else {
            Propagation::Broadcast
        };
        let destination_type = DestinationType::from_bits(flags >> 2);
        let packet_type = PacketType::from_bits(flags);
        let hops = bytes[1];
        if hops >= MAX_HOPS {
            return Err(Error::HopLimit);
        }

        let mut off = 2;
        let transport = match header_type {
            HeaderType::Type2 => {
                let h = AddressHash::from_slice(&bytes[off..]).ok_or(Error::Truncated)?;
                off += ADDRESS_HASH_LEN;
                Some(h)
            }
            HeaderType::Type1 => None,
        };

        let destination = AddressHash::from_slice(&bytes[off..]).ok_or(Error::Truncated)?;
        off += ADDRESS_HASH_LEN;

        let context = *bytes.get(off).ok_or(Error::Truncated)?;
        off += 1;
        if off == bytes.len() {
            return Err(Error::Truncated);
        }

        Ok(Self {
            ifac,
            header_type,
            context_flag,
            propagation,
            destination_type,
            packet_type,
            hops,
            transport,
            destination,
            context,
            payload: bytes[off..].to_vec(),
        })
    }

    pub(crate) fn address_via(&mut self, transport: Option<AddressHash>) {
        if let Some(transport) = transport {
            self.header_type = HeaderType::Type2;
            self.transport = Some(transport);
        }
    }

    pub fn hash(&self) -> AddressHash {
        AddressHash::from_bytes(
            self.full_hash()[..ADDRESS_HASH_LEN]
                .try_into()
                .expect("32 >= 16"),
        )
    }

    pub fn full_hash(&self) -> [u8; 32] {
        #[cfg(test)]
        crate::probe::hit(crate::probe::Probe::PacketHash);
        let mut sha = Sha256::new();
        sha.update([self.flags() & 0x0F]);
        sha.update(self.destination.as_slice());
        sha.update([self.context]);
        sha.update(&self.payload);
        sha.finalize().into()
    }

    fn flags(&self) -> u8 {
        let mut flags = self.destination_type.to_bits() << 2 | self.packet_type.to_bits();
        if matches!(self.header_type, HeaderType::Type2) {
            flags |= 0b0100_0000;
        }
        if self.context_flag {
            flags |= 0b0010_0000;
        }
        if matches!(self.propagation, Propagation::Transport) {
            flags |= 0b0001_0000;
        }
        flags
    }

    pub fn encoded_len(&self) -> usize {
        let header = match self.header_type {
            HeaderType::Type1 => HEADER_MIN_LEN,
            HeaderType::Type2 => HEADER_MAX_LEN,
        };
        header + self.payload.len()
    }

    pub fn within_mtu(&self) -> bool {
        self.encoded_len() <= MTU
    }

    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(HEADER_MAX_LEN + self.payload.len());
        out.push(self.flags());
        out.push(self.hops);
        if let Some(t) = self.transport {
            out.extend_from_slice(t.as_slice());
        }
        out.extend_from_slice(self.destination.as_slice());
        out.push(self.context);
        out.extend_from_slice(&self.payload);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn announce_flags_round_trip() {
        let p = Packet::decode(&{
            let mut v = vec![0x01, 0x00];
            v.extend_from_slice(&[0xAA; 16]);
            v.push(0x00);
            v.extend_from_slice(b"payload");
            v
        })
        .unwrap();
        assert_eq!(p.packet_type, PacketType::Announce);
        assert_eq!(p.destination_type, DestinationType::Single);
        assert_eq!(p.header_type, HeaderType::Type1);
        assert_eq!(p.propagation, Propagation::Broadcast);
        assert!(!p.context_flag);
        assert!(!p.ifac);
        assert_eq!(p.payload, b"payload");
        assert_eq!(p.encode()[0], 0x01);
    }

    #[test]
    fn context_flag_is_bit_five() {
        let mut v = vec![0x21, 0x00];
        v.extend_from_slice(&[0xAA; 16]);
        v.extend_from_slice(&[0x00, 0x01]);
        let p = Packet::decode(&v).unwrap();
        assert!(p.context_flag);
        assert_eq!(p.packet_type, PacketType::Announce);
        assert_eq!(p.encode()[0], 0x21);
    }

    #[test]
    fn encode_never_sets_the_ifac_flag() {
        let mut v = vec![0x80 | 0x21, 0x03];
        v.extend_from_slice(&[0xAA; 16]);
        v.extend_from_slice(&[0x00, 0x01]);
        let p = Packet::decode(&v).unwrap();
        assert!(p.ifac);
        let wire = p.encode();
        assert_eq!(wire[0] & 0x80, 0);
        assert_eq!(wire[0], 0x21);
        assert_eq!(wire[1..], v[1..]);
    }

    #[test]
    fn truncated_input_is_an_error() {
        assert!(Packet::decode(&[0x01, 0x00]).is_err());
    }

    #[test]
    fn an_empty_data_field_is_rejected() {
        let mut v = vec![0x00, 0x00];
        v.extend_from_slice(&[0xAA; 16]);
        v.push(0x00);
        assert_eq!(Packet::decode(&v), Err(Error::Truncated));
        v.push(0x01);
        assert_eq!(Packet::decode(&v).unwrap().payload, [0x01]);

        let mut v = vec![0x40, 0x00];
        v.extend_from_slice(&[0xAA; 32]);
        v.push(0x00);
        assert_eq!(Packet::decode(&v), Err(Error::Truncated));
    }

    #[test]
    fn header_two_puts_the_transport_id_first() {
        let mut v = vec![0x40, 0x00];
        v.extend_from_slice(&[0x11; 16]);
        v.extend_from_slice(&[0x22; 16]);
        v.extend_from_slice(&[0x00, 0x01]);
        let p = Packet::decode(&v).unwrap();
        assert_eq!(p.transport.unwrap().as_slice(), &[0x11; 16]);
        assert_eq!(p.destination.as_slice(), &[0x22; 16]);
        assert_eq!(p.encode(), v);
    }

    #[test]
    fn hops_at_the_ceiling_are_rejected() {
        let mut v = vec![0x00, MAX_HOPS - 1];
        v.extend_from_slice(&[0xAA; 16]);
        v.extend_from_slice(&[0x00, 0x01]);
        assert!(Packet::decode(&v).is_ok());
        v[1] = MAX_HOPS;
        assert_eq!(Packet::decode(&v), Err(Error::HopLimit));
    }

    #[test]
    fn oversize_input_is_rejected() {
        assert!(matches!(
            Packet::decode(&vec![0u8; MTU + 1]),
            Err(Error::Oversize)
        ));
        assert!(Packet::decode(&vec![0u8; MTU]).is_ok());
    }

    #[test]
    fn mtu_and_mdu_bounds() {
        let mut p = Packet::decode(&{
            let mut v = vec![0x00, 0x00];
            v.extend_from_slice(&[0xAA; 16]);
            v.extend_from_slice(&[0x00, 0x01]);
            v
        })
        .unwrap();
        p.payload = vec![0u8; MDU];
        assert!(p.within_mtu());
        p.payload = vec![0u8; MTU - HEADER_MIN_LEN];
        assert!(p.within_mtu());
        p.payload = vec![0u8; MTU - HEADER_MIN_LEN + 1];
        assert!(!p.within_mtu());
    }

    #[test]
    fn full_hash_streams_the_masked_header() {
        for flags in 0..=0x7Fu8 {
            let mut raw = vec![flags, 7];
            if flags & 0x40 != 0 {
                raw.extend_from_slice(&[0xBB; 16]);
            }
            raw.extend_from_slice(&[0xAA; 16]);
            raw.push(0x0E);
            raw.extend_from_slice(b"payload bytes");
            let p = Packet::decode(&raw).unwrap();
            let wire = p.encode();
            let mut hashable = vec![wire[0] & 0x0F];
            hashable.extend_from_slice(&wire[wire.len() - 16 - 1 - 13..]);
            assert_eq!(
                p.full_hash(),
                crate::hash::full_hash(&hashable),
                "{flags:#04x}"
            );

            let mut moved = p.clone();
            moved.hops = 0;
            moved.header_type = HeaderType::Type2;
            moved.transport = Some(AddressHash::from_bytes([0xCC; 16]));
            moved.propagation = Propagation::Transport;
            moved.context_flag = !moved.context_flag;
            assert_eq!(moved.full_hash(), p.full_hash());
        }
    }

    #[test]
    fn packet_hash_matches_rns_request_id() {
        let raw = hex::decode(
            "0c00e83cb1d07bf63284ec96514304f2968809d0572c505e36c218000000000000\
             0002d73c7bae548832cc812652952250be37815ddba83dc19dd524bd54d2582bf58\
             96f91bd15bc04e6488955bef5ecdad979431ec22ba1316d1ba01a9ed425e666c4be\
             c72382a3a3b44dc12821925b5ab4b1",
        )
        .unwrap();
        let packet = Packet::decode(&raw).unwrap();
        assert_eq!(
            packet.hash().to_string(),
            "9ab513b3bba3e87c5878bba6bf421119"
        );
    }
}
