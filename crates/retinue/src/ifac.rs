use alloc::vec::Vec;

use core::fmt;

use ed25519_dalek::{Signer, SigningKey};
use hkdf::Hkdf;
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;

use crate::{Error, Result};

pub const MIN_SIZE: usize = 1;
pub const MAX_SIZE: usize = 64;

const MAX_PACKET: usize = crate::link::MAX_MTU as usize;
pub const STREAM_SIZE: usize = 16;
pub const SERIAL_SIZE: usize = 8;
#[deprecated(note = "use STREAM_SIZE or SERIAL_SIZE for the carrier class")]
pub const DEFAULT_SIZE: usize = SERIAL_SIZE;

const IFAC_SALT: [u8; 32] = [
    0xad, 0xf5, 0x4d, 0x88, 0x2c, 0x9a, 0x9b, 0x80, 0x77, 0x1e, 0xb4, 0x99, 0x5d, 0x70, 0x2d, 0x4a,
    0x3e, 0x73, 0x33, 0x91, 0xb2, 0xa0, 0xf5, 0x3f, 0x41, 0x6d, 0x9f, 0x90, 0x7e, 0x55, 0xcf, 0xf8,
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConfigError {
    MissingCredentials,
    InvalidSize,
}

impl fmt::Display for ConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MissingCredentials => {
                f.write_str("IFAC needs a network name, a passphrase, or both")
            }
            Self::InvalidSize => f.write_str("IFAC size must be between 1 and 64 bytes"),
        }
    }
}

impl core::error::Error for ConfigError {}

#[derive(Clone)]
pub struct Ifac {
    key: [u8; 64],
    signing: SigningKey,
    size: usize,
}

impl fmt::Debug for Ifac {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Ifac").field("size", &self.size).finish()
    }
}

impl Ifac {
    pub fn new(
        network_name: Option<&str>,
        passphrase: Option<&str>,
        size: usize,
    ) -> core::result::Result<Self, ConfigError> {
        if network_name.is_none() && passphrase.is_none() {
            return Err(ConfigError::MissingCredentials);
        }
        if !(MIN_SIZE..=MAX_SIZE).contains(&size) {
            return Err(ConfigError::InvalidSize);
        }

        let mut origin = Vec::with_capacity(64);
        if let Some(name) = network_name {
            origin.extend_from_slice(&Sha256::digest(name.as_bytes()));
        }
        if let Some(phrase) = passphrase {
            origin.extend_from_slice(&Sha256::digest(phrase.as_bytes()));
        }
        let origin_hash = Sha256::digest(&origin);

        let hkdf = Hkdf::<Sha256>::new(Some(&IFAC_SALT), &origin_hash);
        let mut key = [0_u8; 64];
        hkdf.expand(&[], &mut key)
            .expect("64 bytes is a valid SHA-256 HKDF output");

        let seed: [u8; 32] = key[32..]
            .try_into()
            .expect("the IFAC identity key contains an Ed25519 seed");
        Ok(Self {
            key,
            signing: SigningKey::from_bytes(&seed),
            size,
        })
    }

    pub fn for_stream(
        network_name: Option<&str>,
        passphrase: Option<&str>,
    ) -> core::result::Result<Self, ConfigError> {
        Self::new(network_name, passphrase, STREAM_SIZE)
    }

    pub fn for_serial(
        network_name: Option<&str>,
        passphrase: Option<&str>,
    ) -> core::result::Result<Self, ConfigError> {
        Self::new(network_name, passphrase, SERIAL_SIZE)
    }

    #[deprecated(note = "use Ifac::for_stream for TCP/UDP peers, Ifac::for_serial for serial ones")]
    pub fn with_default_size(
        network_name: Option<&str>,
        passphrase: Option<&str>,
    ) -> core::result::Result<Self, ConfigError> {
        Self::for_serial(network_name, passphrase)
    }

    pub fn from_config_bits(
        network_name: Option<&str>,
        passphrase: Option<&str>,
        ifac_size_bits: Option<u32>,
        default_size: usize,
    ) -> core::result::Result<Option<Self>, ConfigError> {
        fn set(value: Option<&str>) -> Option<&str> {
            value.filter(|v| !v.is_empty() && *v != "None")
        }
        let (network_name, passphrase) = (set(network_name), set(passphrase));
        if network_name.is_none() && passphrase.is_none() {
            return Ok(None);
        }
        let size = match ifac_size_bits {
            Some(bits) if bits >= 8 => usize::try_from(bits / 8).unwrap_or(usize::MAX),
            _ => default_size,
        };
        Self::new(network_name, passphrase, size).map(Some)
    }

    pub fn size(&self) -> usize {
        self.size
    }

    pub fn seal(&self, packet: &[u8]) -> Result<Vec<u8>> {
        if packet.len() < 2 {
            return Err(Error::Truncated);
        }
        if packet.len() > MAX_PACKET {
            return Err(Error::Oversize);
        }

        let mut logical = packet.to_vec();
        logical[0] &= 0x7f;
        let ifac = self.code(&logical);

        let mut wire = Vec::with_capacity(logical.len() + self.size);
        wire.push(logical[0]);
        wire.push(logical[1]);
        wire.extend_from_slice(&ifac);
        wire.extend_from_slice(&logical[2..]);

        self.apply_mask(&mut wire, &ifac);
        wire[0] |= 0x80;
        Ok(wire)
    }

    pub fn open(&self, frame: &[u8]) -> Result<Vec<u8>> {
        if frame.len() < 2 + self.size {
            return Err(Error::Truncated);
        }
        if frame.len() > MAX_PACKET + self.size {
            return Err(Error::Oversize);
        }

        if frame[0] & 0x80 == 0 {
            return Err(Error::BadIfac);
        }

        let ifac = &frame[2..2 + self.size];
        let mut unmasked = frame.to_vec();
        self.apply_mask(&mut unmasked, ifac);

        let mut logical = Vec::with_capacity(frame.len() - self.size);
        logical.push(unmasked[0] & 0x7f);
        logical.push(unmasked[1]);
        logical.extend_from_slice(&unmasked[2 + self.size..]);

        if !bool::from(self.code(&logical).as_slice().ct_eq(ifac)) {
            return Err(Error::BadIfac);
        }
        Ok(logical)
    }

    fn code(&self, packet: &[u8]) -> Vec<u8> {
        let signature = self.signing.sign(packet).to_bytes();
        signature[signature.len() - self.size..].to_vec()
    }

    fn apply_mask(&self, packet: &mut [u8], ifac: &[u8]) {
        let mask = mask(&self.key, ifac, packet.len());
        for (index, (byte, mask_byte)) in packet.iter_mut().zip(mask).enumerate() {
            if index <= 1 || index >= 2 + self.size {
                *byte ^= mask_byte;
            }
        }
    }
}

fn mask(salt: &[u8], ikm: &[u8], len: usize) -> Vec<u8> {
    use hmac::{Hmac, KeyInit, Mac};
    let (prk, _) = Hkdf::<Sha256>::extract(Some(salt), ikm);
    let keyed = <Hmac<Sha256> as KeyInit>::new_from_slice(&prk).expect("HMAC takes any key length");
    let mut out = Vec::with_capacity(len + 32);
    let mut block = [0_u8; 32];
    let mut counter = 1_u8;
    while out.len() < len {
        let mut mac = keyed.clone();
        if !out.is_empty() {
            mac.update(&block);
        }
        mac.update(&[counter]);
        block = mac.finalize().into_bytes().into();
        out.extend_from_slice(&block);
        counter = counter.wrapping_add(1);
    }
    out.truncate(len);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    const LOGICAL_HEX: &str =
        "0800c3421c254bb3b6e25d8040f395d960f900726574696e75652d696661632d66697874757265";
    const ORACLE_WIRE: &[u8] = include_bytes!("../tests/fixtures/ifac_packet.bin");

    fn oracle_ifac() -> Ifac {
        Ifac::new(Some("retinue-ifac"), Some("wire-compatibility"), 8).unwrap()
    }

    #[test]
    fn matches_pinned_rns_wire_bytes() {
        let logical = hex::decode(LOGICAL_HEX).unwrap();
        let ifac = oracle_ifac();
        assert_eq!(ifac.seal(&logical).unwrap(), ORACLE_WIRE);
        assert_eq!(ifac.open(ORACLE_WIRE).unwrap(), logical);
    }

    #[test]
    fn every_sealed_packet_carries_the_flag_on_the_wire() {
        let ifac = oracle_ifac();
        let base = hex::decode(LOGICAL_HEX).unwrap();
        let mut agreeing = 0_usize;
        for nonce in 0..64_u8 {
            let mut logical = base.clone();
            *logical.last_mut().unwrap() = nonce;
            let wire = ifac.seal(&logical).unwrap();

            assert_eq!(
                wire[0] & 0x80,
                0x80,
                "packet {nonce} went out with the IFAC flag clear",
            );
            assert_eq!(
                ifac.open(&wire).unwrap(),
                logical,
                "packet {nonce} did not survive its own envelope",
            );

            let mut unmasked = wire.clone();
            unmasked[0] &= 0x7f;
            ifac.apply_mask(&mut unmasked, &wire[2..2 + ifac.size]);
            if unmasked[0] & 0x80 != 0 {
                agreeing += 1;
            }
        }
        assert!(
            (1..64).contains(&agreeing),
            "the masked header's flag bit should vary across packets, saw {agreeing}/64",
        );
    }

    #[test]
    fn a_frame_flagged_only_on_the_wire_is_accepted() {
        let ifac = oracle_ifac();
        let logical = hex::decode(LOGICAL_HEX).unwrap();
        let code = ifac.code(&logical);

        let mut wire = Vec::with_capacity(logical.len() + ifac.size);
        wire.push(logical[0]);
        wire.push(logical[1]);
        wire.extend_from_slice(&code);
        wire.extend_from_slice(&logical[2..]);
        ifac.apply_mask(&mut wire, &code);
        wire[0] |= 0x80;

        assert_eq!(ifac.open(&wire).unwrap(), logical);

        let mut unflagged = wire.clone();
        unflagged[0] &= 0x7f;
        assert_eq!(ifac.open(&unflagged), Err(Error::BadIfac));
    }

    #[test]
    fn wrong_credentials_and_mutation_are_rejected() {
        let wrong = Ifac::new(Some("retinue-ifac"), Some("wrong"), 8).unwrap();
        assert_eq!(wrong.open(ORACLE_WIRE), Err(Error::BadIfac));

        let mut changed = ORACLE_WIRE.to_vec();
        *changed.last_mut().unwrap() ^= 1;
        assert_eq!(oracle_ifac().open(&changed), Err(Error::BadIfac));
    }

    #[test]
    fn every_protocol_code_size_round_trips() {
        let logical = hex::decode(LOGICAL_HEX).unwrap();
        for size in MIN_SIZE..=MAX_SIZE {
            let ifac = Ifac::new(Some("private-ret"), None, size).unwrap();
            let wire = ifac.seal(&logical).unwrap();
            assert_eq!(wire.len(), logical.len() + size);
            assert_eq!(ifac.open(&wire).unwrap(), logical);
        }
    }

    #[test]
    fn credentials_and_size_are_required() {
        assert!(matches!(
            Ifac::new(None, None, SERIAL_SIZE),
            Err(ConfigError::MissingCredentials)
        ));
        assert!(matches!(
            Ifac::new(Some("name"), None, 0),
            Err(ConfigError::InvalidSize)
        ));
        assert!(matches!(
            Ifac::new(Some("name"), None, MAX_SIZE + 1),
            Err(ConfigError::InvalidSize)
        ));
    }

    #[test]
    fn carrier_defaults_match_rns() {
        assert_eq!(Ifac::for_stream(Some("n"), None).unwrap().size(), 16);
        assert_eq!(Ifac::for_serial(Some("n"), None).unwrap().size(), 8);
        #[allow(deprecated)]
        let legacy = Ifac::with_default_size(Some("n"), None).unwrap();
        assert_eq!(legacy.size(), SERIAL_SIZE);
    }

    #[test]
    fn config_bits_follow_rns_parsing() {
        let size = |name, pass, bits| {
            Ifac::from_config_bits(name, pass, bits, STREAM_SIZE).map(|i| i.map(|i| i.size()))
        };
        assert_eq!(size(Some("n"), None, None), Ok(Some(16)));
        assert_eq!(size(Some("n"), None, Some(7)), Ok(Some(16)));
        assert_eq!(size(Some("n"), None, Some(8)), Ok(Some(1)));
        assert_eq!(size(None, Some("p"), Some(130)), Ok(Some(16)));
        assert_eq!(size(Some("n"), Some("p"), Some(512)), Ok(Some(64)));
        assert_eq!(
            size(Some("n"), None, Some(520)),
            Err(ConfigError::InvalidSize)
        );
        assert_eq!(size(Some(""), Some("None"), Some(64)), Ok(None));
        assert_eq!(size(None, None, None), Ok(None));

        let logical = hex::decode(LOGICAL_HEX).unwrap();
        let alone = Ifac::new(Some("n"), None, 8).unwrap().seal(&logical);
        let with_none = Ifac::from_config_bits(Some("n"), Some("None"), Some(64), STREAM_SIZE)
            .unwrap()
            .unwrap()
            .seal(&logical);
        assert_eq!(alone, with_none);
    }

    #[test]
    fn the_mask_is_hkdf_and_wraps_its_counter_past_255_blocks() {
        let mut expected = vec![0_u8; 255 * 32];
        Hkdf::<Sha256>::new(Some(b"salt"), b"ikm")
            .expand(&[], &mut expected)
            .unwrap();
        let long = mask(b"salt", b"ikm", 300 * 32);
        assert_eq!(long[..255 * 32], expected[..]);
        assert_ne!(long[255 * 32..256 * 32], long[..32]);
        let ifac = oracle_ifac();
        let mut logical = vec![0x55_u8; 16_384];
        logical[0] = 0x08;
        assert_eq!(ifac.open(&ifac.seal(&logical).unwrap()).unwrap(), logical);
    }

    #[test]
    fn oversized_logical_and_carrier_packets_are_rejected() {
        let ifac = oracle_ifac();
        assert_eq!(ifac.seal(&vec![0_u8; MAX_PACKET + 1]), Err(Error::Oversize));
        assert_eq!(
            ifac.open(&vec![0_u8; MAX_PACKET + ifac.size() + 1]),
            Err(Error::Oversize)
        );
    }
}
