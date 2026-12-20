#[allow(unused_imports)]
use alloc::string::ToString;

use alloc::vec::Vec;

use crate::destination::DestinationName;
use crate::hash::AddressHash;
use crate::packet::{DestinationType, HeaderType, Packet, PacketType, Propagation};

pub const TAG_LEN: usize = 16;

pub const CTX_PATH_RESPONSE: u8 = 0x0b;

pub fn path_request_destination() -> AddressHash {
    DestinationName::new("rnstransport", ["path", "request"]).plain_hash()
}

pub fn path_request(target: AddressHash, tag: &[u8; TAG_LEN]) -> Packet {
    path_request_via(target, None, tag)
}

pub fn path_request_via(target: AddressHash, requestor: Option<AddressHash>, tag: &[u8]) -> Packet {
    let mut payload = Vec::with_capacity(2 * crate::hash::ADDRESS_HASH_LEN + TAG_LEN);
    payload.extend_from_slice(target.as_slice());
    if let Some(requestor) = requestor {
        payload.extend_from_slice(requestor.as_slice());
    }
    payload.extend_from_slice(&tag[..tag.len().min(TAG_LEN)]);

    Packet {
        ifac: false,
        header_type: HeaderType::Type1,
        context_flag: false,
        propagation: Propagation::Broadcast,
        destination_type: DestinationType::Plain,
        packet_type: PacketType::Data,
        hops: 0,
        transport: None,
        destination: path_request_destination(),
        context: 0,
        payload,
    }
}

pub fn parse_request(packet: &Packet) -> Option<AddressHash> {
    PathRequest::parse(packet).map(|request| request.target)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PathRequest {
    pub target: AddressHash,
    pub requestor: Option<AddressHash>,
    tag: [u8; TAG_LEN],
    tag_len: u8,
    pub stamp: Option<[u8; crate::network_stamp::STAMP_LEN]>,
}

impl PathRequest {
    pub fn parse(packet: &Packet) -> Option<Self> {
        if packet.packet_type != PacketType::Data
            || packet.destination_type != DestinationType::Plain
            || packet.destination != path_request_destination()
        {
            return None;
        }
        let data = &packet.payload;
        let target = AddressHash::from_slice(data)?;
        let stamp = if data.len() == 64 && data[48] == crate::network_stamp::EXT_MARKER {
            Some(data[50..64].try_into().ok()?)
        } else {
            None
        };
        let hash_len = crate::hash::ADDRESS_HASH_LEN;
        let (requestor, tag) = if data.len() > 2 * hash_len {
            (
                AddressHash::from_slice(&data[hash_len..]),
                &data[2 * hash_len..],
            )
        } else {
            (None, &data[hash_len..])
        };
        let tag = &tag[..tag.len().min(TAG_LEN)];
        let mut bytes = [0; TAG_LEN];
        bytes[..tag.len()].copy_from_slice(tag);
        Some(Self {
            target,
            requestor,
            tag: bytes,
            tag_len: tag.len() as u8,
            stamp,
        })
    }

    pub fn stamp_valid(&self, cost: crate::stamp::StampCost) -> bool {
        match (self.stamp, self.tag()) {
            (Some(stamp), Some(tag)) => crate::stamp::detached_valid(
                &crate::network_stamp::path_material(self.target, tag),
                &stamp,
                cost,
            ),
            _ => false,
        }
    }

    pub fn tag(&self) -> Option<&[u8]> {
        (self.tag_len > 0).then(|| &self.tag[..usize::from(self.tag_len)])
    }

    pub fn unique_tag(&self) -> Option<AddressHash> {
        let tag = self.tag()?;
        let mut key = [0; crate::hash::ADDRESS_HASH_LEN + TAG_LEN];
        key[..crate::hash::ADDRESS_HASH_LEN].copy_from_slice(self.target.as_slice());
        key[crate::hash::ADDRESS_HASH_LEN..][..tag.len()].copy_from_slice(tag);
        Some(AddressHash::of(
            &key[..crate::hash::ADDRESS_HASH_LEN + tag.len()],
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn path_request_destination_matches_rns() {
        assert_eq!(
            path_request_destination().to_string(),
            "6b9f66014d9853faab220fba47d02761",
        );
    }

    #[test]
    fn path_request_layout() {
        let target = AddressHash::from_bytes([
            0x00, 0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88, 0x99, 0xaa, 0xbb, 0xcc, 0xdd,
            0xee, 0xff,
        ]);
        let tag = [0xAB; TAG_LEN];
        let p = path_request(target, &tag);

        assert_eq!(p.packet_type, PacketType::Data);
        assert_eq!(p.destination_type, DestinationType::Plain);
        assert_eq!(p.destination, path_request_destination());
        assert_eq!(&p.payload[..16], target.as_slice());
        assert_eq!(&p.payload[16..], &tag);

        let round = Packet::decode(&p.encode()).unwrap();
        assert_eq!(round.payload, p.payload);
        assert_eq!(round.destination_type, DestinationType::Plain);
    }

    #[test]
    fn parse_request_recovers_the_target() {
        let target = AddressHash::from_bytes([0x5A; 16]);
        let tag = [0x11; TAG_LEN];
        let req = path_request(target, &tag);
        let round = Packet::decode(&req.encode()).unwrap();
        assert_eq!(parse_request(&round), Some(target));
    }

    #[test]
    fn parse_request_rejects_non_requests() {
        let mut wrong_dest = path_request(AddressHash::from_bytes([1; 16]), &[0; TAG_LEN]);
        wrong_dest.destination = AddressHash::from_bytes([0xFF; 16]);
        assert_eq!(parse_request(&wrong_dest), None);

        let mut wrong_type = path_request(AddressHash::from_bytes([1; 16]), &[0; TAG_LEN]);
        wrong_type.packet_type = PacketType::Announce;
        assert_eq!(parse_request(&wrong_type), None);

        let mut short = path_request(AddressHash::from_bytes([1; 16]), &[0; TAG_LEN]);
        short.payload.truncate(8);
        assert_eq!(parse_request(&short), None);
    }

    #[test]
    fn path_request_tags_are_read_as_rns_reads_them() {
        let target = AddressHash::from_bytes([0x5A; 16]);
        let two = PathRequest::parse(&path_request(target, &[0x11; TAG_LEN])).unwrap();
        assert_eq!(two.target, target);
        assert_eq!(two.requestor, None);
        assert_eq!(two.tag(), Some(&[0x11; TAG_LEN][..]));

        let via = Some(AddressHash::from_bytes([0x33; 16]));
        let three = PathRequest::parse(&path_request_via(target, via, &[0x22; TAG_LEN])).unwrap();
        assert_eq!(three.requestor, Some(AddressHash::from_bytes([0x33; 16])));
        assert_eq!(three.tag(), Some(&[0x22; TAG_LEN][..]));

        let mut long = path_request(target, &[0x44; TAG_LEN]);
        long.payload.extend_from_slice(&[0x55; 20]);
        let long = PathRequest::parse(&long).unwrap();
        assert_eq!(long.tag().map(<[u8]>::len), Some(TAG_LEN), "truncated");

        let mut short_tag = path_request(target, &[0x66; TAG_LEN]);
        short_tag.payload.truncate(20);
        let short_tag = PathRequest::parse(&short_tag).unwrap();
        assert_eq!(short_tag.tag(), Some(&[0x66; 4][..]));

        let mut tagless = path_request(target, &[0; TAG_LEN]);
        tagless.payload.truncate(16);
        let tagless = PathRequest::parse(&tagless).unwrap();
        assert_eq!((tagless.tag(), tagless.unique_tag()), (None, None));

        assert_ne!(two.unique_tag(), three.unique_tag());
        assert_ne!(
            two.unique_tag(),
            PathRequest::parse(&path_request(AddressHash::from_bytes([1; 16]), &[0x11; 16]))
                .unwrap()
                .unique_tag(),
            "the same tag for another target is another request"
        );
    }
}

pub fn stamped_path_request(
    target: AddressHash,
    requestor: AddressHash,
    tag: &[u8; TAG_LEN],
    stamp: &[u8; crate::network_stamp::STAMP_LEN],
) -> Packet {
    let mut packet = path_request_via(target, Some(requestor), tag);
    packet
        .payload
        .extend_from_slice(&[crate::network_stamp::EXT_MARKER, 0]);
    packet.payload.extend_from_slice(stamp);
    packet
}
