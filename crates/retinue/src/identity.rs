use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};
use x25519_dalek::{PublicKey as XPublicKey, StaticSecret};

use crate::hash::AddressHash;
use crate::{Error, Result};

pub const KEY_LEN: usize = 32;

pub const IDENTITY_LEN: usize = KEY_LEN * 2;

pub const SIGNATURE_LEN: usize = 64;

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Identity {
    x25519: XPublicKey,
    ed25519: VerifyingKey,
    hash: AddressHash,
}

impl Identity {
    pub fn new(x25519: XPublicKey, ed25519: VerifyingKey) -> Self {
        let mut buf = [0u8; IDENTITY_LEN];
        buf[..KEY_LEN].copy_from_slice(x25519.as_bytes());
        buf[KEY_LEN..].copy_from_slice(ed25519.as_bytes());
        let hash = AddressHash::of(&buf);
        Self {
            x25519,
            ed25519,
            hash,
        }
    }

    pub fn from_public_bytes(bytes: &[u8; IDENTITY_LEN]) -> Result<Self> {
        let x: [u8; KEY_LEN] = bytes[..KEY_LEN].try_into().expect("half of 64 is 32");
        let e: [u8; KEY_LEN] = bytes[KEY_LEN..].try_into().expect("half of 64 is 32");
        let ed25519 = VerifyingKey::from_bytes(&e).map_err(|_| Error::BadKey)?;
        Ok(Self::new(XPublicKey::from(x), ed25519))
    }

    pub fn to_public_bytes(&self) -> [u8; IDENTITY_LEN] {
        let mut out = [0u8; IDENTITY_LEN];
        out[..KEY_LEN].copy_from_slice(self.x25519.as_bytes());
        out[KEY_LEN..].copy_from_slice(self.ed25519.as_bytes());
        out
    }

    pub fn x25519_bytes(&self) -> &[u8; KEY_LEN] {
        self.x25519.as_bytes()
    }

    pub fn ed25519_bytes(&self) -> &[u8; KEY_LEN] {
        self.ed25519.as_bytes()
    }

    #[cfg_attr(not(feature = "alloc"), allow(dead_code))]
    pub(crate) fn x25519(&self) -> &XPublicKey {
        &self.x25519
    }

    pub fn hash(&self) -> AddressHash {
        self.hash
    }

    pub fn verify(&self, message: &[u8], signature: &[u8; SIGNATURE_LEN]) -> bool {
        let sig = Signature::from_bytes(signature);
        self.ed25519.verify_strict(message, &sig).is_ok()
    }
}

impl core::fmt::Debug for Identity {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "Identity({})", self.hash)
    }
}

#[derive(Clone)]
pub struct PrivateIdentity {
    x25519: StaticSecret,
    ed25519: SigningKey,
    public: Identity,
}

impl PrivateIdentity {
    pub fn from_secret_bytes(bytes: &[u8; IDENTITY_LEN]) -> Self {
        let x: [u8; KEY_LEN] = bytes[..KEY_LEN].try_into().expect("half of 64 is 32");
        let e: [u8; KEY_LEN] = bytes[KEY_LEN..].try_into().expect("half of 64 is 32");

        let x25519 = StaticSecret::from(x);
        let ed25519 = SigningKey::from_bytes(&e);
        let public = Identity::new(XPublicKey::from(&x25519), ed25519.verifying_key());

        Self {
            x25519,
            ed25519,
            public,
        }
    }

    pub fn to_secret_bytes(&self) -> [u8; IDENTITY_LEN] {
        let mut out = [0u8; IDENTITY_LEN];
        out[..KEY_LEN].copy_from_slice(&self.x25519.to_bytes());
        out[KEY_LEN..].copy_from_slice(self.ed25519.as_bytes());
        out
    }

    pub fn public(&self) -> &Identity {
        &self.public
    }

    pub fn hash(&self) -> AddressHash {
        self.public.hash
    }

    pub fn sign(&self, message: &[u8]) -> [u8; SIGNATURE_LEN] {
        self.ed25519.sign(message).to_bytes()
    }

    #[cfg_attr(not(feature = "alloc"), allow(dead_code))]
    pub(crate) fn diffie_hellman(&self, peer: &XPublicKey) -> [u8; KEY_LEN] {
        self.x25519.diffie_hellman(peer).to_bytes()
    }
}

impl core::fmt::Debug for PrivateIdentity {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "PrivateIdentity({})", self.public.hash)
    }
}
