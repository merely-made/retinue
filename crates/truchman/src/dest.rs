use sha2::{Digest, Sha256};

use crate::encoding::{base32_encode, base64_decode, base64_encode};
use crate::{Error, Result};

pub const SIGNATURE_ED25519: u16 = 7;

const CERT_AT: usize = 384;
const HEADER_LEN: usize = CERT_AT + 3;

#[derive(Clone, PartialEq, Eq, Hash)]
pub struct Destination {
    bytes: Vec<u8>,
}

impl Destination {
    pub fn from_base64(text: &str) -> Result<Self> {
        let bytes = base64_decode(text).ok_or(Error::InvalidInput("destination is not base64"))?;
        Self::from_bytes(bytes)
    }

    pub fn from_bytes(bytes: Vec<u8>) -> Result<Self> {
        match public_len(&bytes) {
            Some(len) if len == bytes.len() => Ok(Self { bytes }),
            _ => Err(Error::InvalidInput(
                "destination length disagrees with its certificate",
            )),
        }
    }

    pub fn as_bytes(&self) -> &[u8] {
        &self.bytes
    }

    pub fn to_base64(&self) -> String {
        base64_encode(&self.bytes)
    }

    pub fn b32(&self) -> String {
        let mut name = base32_encode(&Sha256::digest(&self.bytes));
        name.push_str(".b32.i2p");
        name
    }
}

impl core::fmt::Debug for Destination {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_tuple("Destination").field(&self.b32()).finish()
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct PrivateKey {
    base64: String,
    public: Destination,
}

impl PrivateKey {
    pub fn from_base64(text: &str) -> Result<Self> {
        let text = text.trim();
        let bytes = base64_decode(text).ok_or(Error::InvalidInput("private key is not base64"))?;
        let len =
            public_len(&bytes)
                .filter(|&len| len < bytes.len())
                .ok_or(Error::InvalidInput(
                    "private key is shorter than its destination",
                ))?;
        let public = Destination::from_bytes(bytes[..len].to_vec())?;
        Ok(Self {
            base64: text.to_string(),
            public,
        })
    }

    pub fn destination(&self) -> &Destination {
        &self.public
    }

    pub fn expose_base64(&self) -> &str {
        &self.base64
    }
}

impl core::fmt::Debug for PrivateKey {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_tuple("PrivateKey")
            .field(&self.public.b32())
            .finish()
    }
}

fn public_len(bytes: &[u8]) -> Option<usize> {
    let cert = bytes.get(CERT_AT + 1..HEADER_LEN)?;
    Some(HEADER_LEN + usize::from(u16::from_be_bytes([cert[0], cert[1]])))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) fn sample(seed: u8) -> (Vec<u8>, Vec<u8>) {
        let mut public: Vec<u8> = (0..CERT_AT).map(|i| (i as u8).wrapping_mul(seed)).collect();
        public.extend([5, 0, 4, 0, 7, 0, 4]);
        let mut private = public.clone();
        private.extend([seed; 256 + 32]);
        (public, private)
    }

    #[test]
    fn a_private_key_yields_its_destination_and_b32() {
        let (public, private) = sample(3);
        let key = PrivateKey::from_base64(&base64_encode(&private)).unwrap();
        assert_eq!(key.destination().as_bytes(), public.as_slice());
        let dest = Destination::from_base64(&base64_encode(&public)).unwrap();
        assert_eq!(&dest, key.destination());
        let b32 = dest.b32();
        assert_eq!(b32.len(), 52 + ".b32.i2p".len());
        assert!(b32.ends_with(".b32.i2p"));
        assert_eq!(&b32[..52], base32_encode(&Sha256::digest(&public)));
        assert!(!format!("{key:?}").contains(key.expose_base64()));
    }

    #[test]
    fn lengths_must_agree_with_the_certificate() {
        let (public, _) = sample(1);
        assert!(Destination::from_bytes(public[..public.len() - 1].to_vec()).is_err());
        let mut long = public.clone();
        long.push(0);
        assert!(Destination::from_bytes(long).is_err());
        assert!(PrivateKey::from_base64(&base64_encode(&public)).is_err());
        assert!(Destination::from_base64("not base64!").is_err());
    }
}
