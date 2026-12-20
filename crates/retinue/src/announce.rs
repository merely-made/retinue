use alloc::vec::Vec;
use core::result::Result as CoreResult;

use crate::destination::destination_hash;
use crate::hash::{AddressHash, NameHash};
use crate::identity::{IDENTITY_LEN, Identity, KEY_LEN, PrivateIdentity, SIGNATURE_LEN};
use crate::packet::{DestinationType, HeaderType, Packet, PacketType, Propagation};
use crate::{Error, Result};

mod verified;

#[cfg(feature = "tokio")]
pub(crate) use verified::VerifiedAnnounces;
pub(crate) use verified::unverified_candidate;

pub const RAND_HASH_LEN: usize = 10;

pub const ANNOUNCE_NONCE_LEN: usize = 5;

pub const ANNOUNCE_TIMEBASE_MAX: u64 = (1_u64 << 40) - 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TimebaseError {
    OutOfRange,
    InvalidBounds,
    Exhausted,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct AnnounceBlob([u8; RAND_HASH_LEN]);

impl AnnounceBlob {
    pub const fn from_wire(bytes: [u8; RAND_HASH_LEN]) -> Self {
        Self(bytes)
    }

    pub fn mint(nonce: [u8; ANNOUNCE_NONCE_LEN], timebase: u64) -> CoreResult<Self, TimebaseError> {
        if timebase > ANNOUNCE_TIMEBASE_MAX {
            return Err(TimebaseError::OutOfRange);
        }
        let mut bytes = [0_u8; RAND_HASH_LEN];
        bytes[..ANNOUNCE_NONCE_LEN].copy_from_slice(&nonce);
        bytes[ANNOUNCE_NONCE_LEN..].copy_from_slice(&timebase.to_be_bytes()[3..]);
        Ok(Self(bytes))
    }

    pub const fn nonce(&self) -> [u8; ANNOUNCE_NONCE_LEN] {
        [self.0[0], self.0[1], self.0[2], self.0[3], self.0[4]]
    }

    pub const fn timebase(&self) -> u64 {
        ((self.0[ANNOUNCE_NONCE_LEN] as u64) << 32)
            | ((self.0[ANNOUNCE_NONCE_LEN + 1] as u64) << 24)
            | ((self.0[ANNOUNCE_NONCE_LEN + 2] as u64) << 16)
            | ((self.0[ANNOUNCE_NONCE_LEN + 3] as u64) << 8)
            | self.0[ANNOUNCE_NONCE_LEN + 4] as u64
    }

    pub const fn into_bytes(self) -> [u8; RAND_HASH_LEN] {
        self.0
    }

    pub const fn as_bytes(&self) -> &[u8; RAND_HASH_LEN] {
        &self.0
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TimebaseGenerator {
    last_emitted: u64,
    reserved_through: u64,
}

impl TimebaseGenerator {
    pub const fn new(last_emitted: u64, reserved_through: u64) -> CoreResult<Self, TimebaseError> {
        if last_emitted > ANNOUNCE_TIMEBASE_MAX || reserved_through > ANNOUNCE_TIMEBASE_MAX {
            return Err(TimebaseError::OutOfRange);
        }
        if last_emitted > reserved_through {
            return Err(TimebaseError::InvalidBounds);
        }
        Ok(Self {
            last_emitted,
            reserved_through,
        })
    }

    pub const fn host(last_emitted: u64) -> CoreResult<Self, TimebaseError> {
        Self::new(last_emitted, ANNOUNCE_TIMEBASE_MAX)
    }

    pub const fn firmware_lease(
        last_emitted: u64,
        reserved_through: u64,
    ) -> CoreResult<Self, TimebaseError> {
        Self::new(last_emitted, reserved_through)
    }

    pub const fn last_emitted(&self) -> u64 {
        self.last_emitted
    }

    pub const fn reserved_through(&self) -> u64 {
        self.reserved_through
    }

    pub fn next(&mut self, source_seconds: u64) -> CoreResult<u64, TimebaseError> {
        if source_seconds > ANNOUNCE_TIMEBASE_MAX {
            return Err(TimebaseError::OutOfRange);
        }
        let after_last = self
            .last_emitted
            .checked_add(1)
            .ok_or(TimebaseError::Exhausted)?;
        let next = source_seconds.max(after_last);
        if next > self.reserved_through {
            return Err(TimebaseError::Exhausted);
        }
        self.last_emitted = next;
        Ok(next)
    }
}

pub const RATCHET_LEN: usize = 32;

pub const MIN_PAYLOAD_LEN: usize =
    IDENTITY_LEN + crate::hash::NAME_HASH_LEN + RAND_HASH_LEN + SIGNATURE_LEN;

#[derive(Clone, Debug)]
pub struct Announce {
    pub identity: Identity,
    pub destination: AddressHash,
    pub name_hash: NameHash,
    pub rand_hash: [u8; RAND_HASH_LEN],
    pub ratchet: Option<[u8; RATCHET_LEN]>,
    pub app_data: Vec<u8>,
    pub network_stamp: Option<crate::network_stamp::NetworkStamp>,
    stamp_extension: Option<[u8; crate::network_stamp::ANNOUNCE_EXT_LEN]>,
}

impl Announce {
    fn signed_message(
        destination: AddressHash,
        identity_public: &[u8; IDENTITY_LEN],
        name_hash: NameHash,
        rand_hash: &[u8; RAND_HASH_LEN],
        ratchet: Option<&[u8; RATCHET_LEN]>,
        app_data: &[u8],
    ) -> Vec<u8> {
        let mut msg = Vec::with_capacity(
            crate::hash::ADDRESS_HASH_LEN
                + IDENTITY_LEN
                + crate::hash::NAME_HASH_LEN
                + RAND_HASH_LEN
                + ratchet.map_or(0, |_| RATCHET_LEN)
                + app_data.len(),
        );
        msg.extend_from_slice(destination.as_slice());
        msg.extend_from_slice(identity_public);
        msg.extend_from_slice(name_hash.as_slice());
        msg.extend_from_slice(rand_hash);
        if let Some(r) = ratchet {
            msg.extend_from_slice(r);
        }
        msg.extend_from_slice(app_data);
        msg
    }

    pub fn decode(packet: &Packet) -> Result<Self> {
        Self::decode_checked(packet, true)
    }

    fn decode_checked(packet: &Packet, verify: bool) -> Result<Self> {
        if packet.packet_type != PacketType::Announce
            || matches!(
                packet.destination_type,
                DestinationType::Plain | DestinationType::Group
            )
        {
            return Err(Error::NotAnAnnounce);
        }

        let ratcheted = packet.context_flag;
        let want = MIN_PAYLOAD_LEN + if ratcheted { RATCHET_LEN } else { 0 };
        if packet.payload.len() < want {
            return Err(Error::Truncated);
        }
        let p = &packet.payload;

        let public: [u8; IDENTITY_LEN] = p[..IDENTITY_LEN].try_into().expect("checked length");
        let mut off = IDENTITY_LEN;
        let name_hash = NameHash::from_slice(&p[off..]).ok_or(Error::Truncated)?;
        off += crate::hash::NAME_HASH_LEN;

        let destination = packet.destination;
        if destination_hash(name_hash, AddressHash::of(&public)) != destination {
            return Err(Error::DestinationMismatch);
        }
        let identity = Identity::from_public_bytes(&public)?;

        let rand_hash: [u8; RAND_HASH_LEN] = p[off..off + RAND_HASH_LEN]
            .try_into()
            .expect("checked length");
        off += RAND_HASH_LEN;

        let ratchet = if ratcheted {
            let r: [u8; RATCHET_LEN] = p[off..off + RATCHET_LEN]
                .try_into()
                .expect("checked length");
            off += RATCHET_LEN;
            Some(r)
        } else {
            None
        };

        let signature: [u8; SIGNATURE_LEN] = p[off..off + SIGNATURE_LEN]
            .try_into()
            .expect("checked length");
        off += SIGNATURE_LEN;

        let app_data = p[off..].to_vec();

        if verify {
            let message = Self::signed_message(
                destination,
                &public,
                name_hash,
                &rand_hash,
                ratchet.as_ref(),
                &app_data,
            );
            #[cfg(test)]
            crate::probe::hit(crate::probe::Probe::AnnounceVerify);
            if !identity.verify(&message, &signature) {
                return Err(Error::BadSignature);
            }
        }

        let network_stamp = crate::network_stamp::NetworkStamp::decode(&app_data);
        let stamp_extension = network_stamp.map(|_| {
            app_data[app_data.len() - crate::network_stamp::ANNOUNCE_EXT_LEN..]
                .try_into()
                .expect("extension length")
        });
        let app_data = if network_stamp.is_some() {
            app_data[..app_data.len() - crate::network_stamp::ANNOUNCE_EXT_LEN].to_vec()
        } else {
            app_data
        };
        Ok(Self {
            network_stamp,
            stamp_extension,
            identity,
            destination,
            name_hash,
            rand_hash,
            ratchet,
            app_data,
        })
    }

    pub fn apply_stamp_policy(&mut self, cost: crate::stamp::StampCost, enforce: bool) -> bool {
        if self.stamp_valid(cost) {
            return true;
        }
        if enforce {
            return false;
        }
        if let Some(extension) = self.stamp_extension.take() {
            self.app_data.extend_from_slice(&extension);
            self.network_stamp = None;
        }
        true
    }

    pub fn stamp_valid(&self, cost: crate::stamp::StampCost) -> bool {
        self.network_stamp.is_some_and(|ext| {
            crate::stamp::detached_valid(
                &crate::network_stamp::destination_material(
                    self.destination,
                    &self.identity,
                    self.name_hash,
                ),
                &ext.stamp,
                cost,
            )
        })
    }

    pub fn ratchet_id(&self) -> Option<NameHash> {
        self.ratchet.map(|r| NameHash::of(&r))
    }
}

pub fn build(
    identity: &PrivateIdentity,
    name_hash: NameHash,
    blob: &AnnounceBlob,
    ratchet: Option<&[u8; RATCHET_LEN]>,
    app_data: &[u8],
) -> Packet {
    let rand_hash = blob.as_bytes();
    let public = identity.public().to_public_bytes();
    let destination = destination_hash(name_hash, identity.hash());

    let message = Announce::signed_message(
        destination,
        &public,
        name_hash,
        rand_hash,
        ratchet,
        app_data,
    );
    let signature = identity.sign(&message);

    let mut payload = Vec::with_capacity(
        IDENTITY_LEN
            + crate::hash::NAME_HASH_LEN
            + RAND_HASH_LEN
            + ratchet.map_or(0, |_| RATCHET_LEN)
            + SIGNATURE_LEN
            + app_data.len(),
    );
    payload.extend_from_slice(&public);
    payload.extend_from_slice(name_hash.as_slice());
    payload.extend_from_slice(rand_hash);
    if let Some(r) = ratchet {
        payload.extend_from_slice(r);
    }
    payload.extend_from_slice(&signature);
    payload.extend_from_slice(app_data);

    Packet {
        ifac: false,
        header_type: HeaderType::Type1,
        context_flag: ratchet.is_some(),
        propagation: Propagation::Broadcast,
        destination_type: DestinationType::Single,
        packet_type: PacketType::Announce,
        hops: 0,
        transport: None,
        destination,
        context: 0,
        payload,
    }
}

const _: () = assert!(RATCHET_LEN == KEY_LEN);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_single_destinations_announce() {
        let id = PrivateIdentity::from_secret_bytes(&[0x51; 64]);
        let name = crate::DestinationName::new("retinue", ["kind"]).name_hash();
        let mut packet = build(
            &id,
            name,
            &AnnounceBlob::from_wire([7; RAND_HASH_LEN]),
            None,
            b"",
        );
        assert!(Announce::decode(&packet).is_ok());
        for kind in [DestinationType::Plain, DestinationType::Group] {
            packet.destination_type = kind;
            assert_eq!(Announce::decode(&packet).err(), Some(Error::NotAnAnnounce));
        }
    }

    #[test]
    fn minted_blob_writes_nonce_then_big_endian_timebase() {
        let blob = AnnounceBlob::mint([0xa1, 0xb2, 0xc3, 0xd4, 0xe5], 0x01_02_03_04_05)
            .expect("40-bit timebase");

        assert_eq!(
            blob.into_bytes(),
            [0xa1, 0xb2, 0xc3, 0xd4, 0xe5, 0x01, 0x02, 0x03, 0x04, 0x05]
        );
    }

    #[test]
    fn ordinal_advances_within_one_source_second() {
        let mut generator = TimebaseGenerator::host(41).expect("valid host ceiling");

        assert_eq!(generator.next(42), Ok(42));
        assert_eq!(generator.next(42), Ok(43));
        assert_eq!(generator.last_emitted(), 43);
    }

    #[test]
    fn ordinal_does_not_regress_when_source_clock_moves_back() {
        let mut generator = TimebaseGenerator::host(100).expect("valid host ceiling");

        assert_eq!(generator.next(3), Ok(101));
        assert_eq!(generator.last_emitted(), 101);
    }

    #[test]
    fn firmware_lease_refuses_an_unreserved_ordinal() {
        let mut generator = TimebaseGenerator::firmware_lease(10, 11).expect("valid lease");

        assert_eq!(generator.next(0), Ok(11));
        assert_eq!(generator.next(0), Err(TimebaseError::Exhausted));
        assert_eq!(generator.last_emitted(), 11);
    }

    #[test]
    fn forty_bit_maximum_is_the_last_mintable_and_emittable_value() {
        let blob = AnnounceBlob::mint([0; ANNOUNCE_NONCE_LEN], ANNOUNCE_TIMEBASE_MAX)
            .expect("40-bit maximum fits");
        assert_eq!(blob.timebase(), ANNOUNCE_TIMEBASE_MAX);
        assert_eq!(
            AnnounceBlob::mint([0; ANNOUNCE_NONCE_LEN], ANNOUNCE_TIMEBASE_MAX + 1),
            Err(TimebaseError::OutOfRange)
        );

        let mut generator = TimebaseGenerator::host(ANNOUNCE_TIMEBASE_MAX)
            .expect("maximum is a valid restored value");
        assert_eq!(
            generator.next(ANNOUNCE_TIMEBASE_MAX),
            Err(TimebaseError::Exhausted)
        );
    }

    #[test]
    fn decoded_fixture_blob_round_trips_without_reminting() {
        let wire = [0xf2, 0xd0, 0x91, 0xf8, 0x87, 0x00, 0x6a, 0x55, 0xa7, 0x8a];
        let decoded = AnnounceBlob::from_wire(wire);

        assert_eq!(decoded.nonce(), [0xf2, 0xd0, 0x91, 0xf8, 0x87]);
        assert_eq!(decoded.timebase(), 0x00_6a_55_a7_8a);
        assert_eq!(decoded.into_bytes(), wire);
    }
}

pub fn build_stamped(
    identity: &PrivateIdentity,
    name_hash: NameHash,
    blob: &AnnounceBlob,
    ratchet: Option<&[u8; RATCHET_LEN]>,
    app_data: &[u8],
    stamp: crate::network_stamp::NetworkStamp,
) -> Packet {
    let mut data = app_data.to_vec();
    data.extend_from_slice(&stamp.encode());
    build(identity, name_hash, blob, ratchet, &data)
}
