use alloc::vec::Vec;

use aes::Aes256;
use aes::cipher::block_padding::Pkcs7;
use aes::cipher::{BlockModeDecrypt, BlockModeEncrypt, InnerIvInit};
use hkdf::Hkdf;
use hmac::{Hmac, KeyInit, Mac};
use sha2::Sha256;
use x25519_dalek::PublicKey as XPublicKey;

use crate::hash::{AddressHash, NameHash};
use crate::identity::{Identity, KEY_LEN, PrivateIdentity};
use crate::{Error, Result};

type Aes256CbcEnc = cbc::Encryptor<Aes256>;
type Aes256CbcDec = cbc::Decryptor<Aes256>;
type HmacSha256 = Hmac<Sha256>;

pub const IV_LEN: usize = 16;

pub const MAC_LEN: usize = 32;

pub const TOKEN_OVERHEAD: usize = IV_LEN + MAC_LEN;

pub const DERIVED_KEY_LEN: usize = 64;

#[derive(Clone)]
pub struct DerivedKeys {
    mac: HmacSha256,
    aes: Aes256,
}

impl DerivedKeys {
    pub fn derive(shared_secret: &[u8; KEY_LEN], salt: AddressHash) -> Self {
        let hk = Hkdf::<Sha256>::new(Some(salt.as_slice()), shared_secret);
        let mut okm = [0u8; DERIVED_KEY_LEN];
        hk.expand(&[], &mut okm)
            .expect("64 bytes is a valid HKDF-SHA256 output length");
        let (sign, enc) = okm.split_at(32);
        #[cfg(test)]
        crate::probe::hit(crate::probe::Probe::TokenKeying);
        Self {
            mac: <HmacSha256 as KeyInit>::new_from_slice(sign).expect("HMAC accepts a 32-byte key"),
            aes: Aes256::new_from_slice(enc).expect("AES-256 takes a 32-byte key"),
        }
    }

    pub fn encrypt(&self, plaintext: &[u8], iv: &[u8; IV_LEN]) -> Vec<u8> {
        let mut buf = Vec::with_capacity(IV_LEN + plaintext.len() + 16 + MAC_LEN);
        buf.extend_from_slice(iv);
        buf.extend_from_slice(plaintext);
        self.seal_in_place(buf, iv)
    }

    pub fn encrypt_owned(&self, mut plaintext: Vec<u8>, iv: &[u8; IV_LEN]) -> Vec<u8> {
        plaintext.reserve_exact(IV_LEN + 16 + MAC_LEN);
        plaintext.splice(0..0, iv.iter().copied());
        self.seal_in_place(plaintext, iv)
    }

    fn seal_in_place(&self, mut buf: Vec<u8>, iv: &[u8; IV_LEN]) -> Vec<u8> {
        let len = buf.len() - IV_LEN;
        buf.resize(IV_LEN + (len / 16 + 1) * 16, 0);
        let ct_len = Aes256CbcEnc::inner_iv_init(self.aes.clone(), iv.into())
            .encrypt_padded::<Pkcs7>(&mut buf[IV_LEN..], len)
            .expect("buffer has a full block of headroom")
            .len();
        buf.truncate(IV_LEN + ct_len);
        let mut mac = self.mac.clone();
        mac.update(&buf);
        buf.extend_from_slice(&mac.finalize().into_bytes());
        buf
    }

    pub fn decrypt(&self, token: &[u8]) -> Result<Vec<u8>> {
        let ciphertext = self.authenticate(token)?;
        let mut buf = ciphertext.to_vec();
        let len = self.decrypt_block(&token[..IV_LEN], &mut buf)?;
        buf.truncate(len);
        Ok(buf)
    }

    pub fn decrypt_owned(&self, mut token: Vec<u8>) -> Result<Vec<u8>> {
        let end = IV_LEN + self.authenticate(&token)?.len();
        let (iv, body) = token[..end].split_at_mut(IV_LEN);
        let len = self.decrypt_block(iv, body)?;
        token.copy_within(IV_LEN..IV_LEN + len, 0);
        token.truncate(len);
        Ok(token)
    }

    fn authenticate<'a>(&self, token: &'a [u8]) -> Result<&'a [u8]> {
        if token.len() <= TOKEN_OVERHEAD {
            return Err(Error::Truncated);
        }
        let (body, tag) = token.split_at(token.len() - MAC_LEN);

        let mut mac = self.mac.clone();
        mac.update(body);
        mac.verify_slice(tag).map_err(|_| Error::BadMac)?;

        let ciphertext = &body[IV_LEN..];
        if ciphertext.is_empty() || ciphertext.len() % 16 != 0 {
            return Err(Error::BadPadding);
        }
        Ok(ciphertext)
    }

    fn decrypt_block(&self, iv: &[u8], buf: &mut [u8]) -> Result<usize> {
        let iv: &[u8; IV_LEN] = iv.try_into().expect("an IV_LEN prefix");
        Aes256CbcDec::inner_iv_init(self.aes.clone(), iv.into())
            .decrypt_padded::<Pkcs7>(buf)
            .map(<[u8]>::len)
            .map_err(|_| Error::BadPadding)
    }
}

pub fn decrypt_to_identity(recipient: &PrivateIdentity, token: &[u8]) -> Result<Vec<u8>> {
    if token.len() < KEY_LEN + TOKEN_OVERHEAD {
        return Err(Error::Truncated);
    }
    let eph: [u8; KEY_LEN] = token[..KEY_LEN].try_into().expect("checked length");
    let shared = recipient.diffie_hellman(&XPublicKey::from(eph));
    let keys = DerivedKeys::derive(&shared, recipient.hash());
    keys.decrypt(&token[KEY_LEN..])
}

pub fn decrypt_with_ratchets<'a>(
    recipient: &PrivateIdentity,
    retained_secrets: impl IntoIterator<Item = &'a [u8; KEY_LEN]>,
    token: &[u8],
) -> Result<(Vec<u8>, NameHash)> {
    let (plaintext, _, secret) = trial_decrypt(recipient, retained_secrets, token)?;
    let public = XPublicKey::from(&x25519_dalek::StaticSecret::from(*secret));
    Ok((plaintext, NameHash::of(public.as_bytes())))
}

pub(crate) fn trial_decrypt<'a>(
    recipient: &PrivateIdentity,
    retained_secrets: impl IntoIterator<Item = &'a [u8; KEY_LEN]>,
    token: &[u8],
) -> Result<(Vec<u8>, usize, &'a [u8; KEY_LEN])> {
    if token.len() < KEY_LEN + TOKEN_OVERHEAD {
        return Err(Error::Truncated);
    }
    let eph: [u8; KEY_LEN] = token[..KEY_LEN].try_into().expect("checked length");
    let eph = XPublicKey::from(eph);

    for (index, retained) in retained_secrets.into_iter().enumerate() {
        let shared = x25519_dalek::StaticSecret::from(*retained)
            .diffie_hellman(&eph)
            .to_bytes();
        let keys = DerivedKeys::derive(&shared, recipient.hash());
        match keys.decrypt(&token[KEY_LEN..]) {
            Ok(plaintext) => return Ok((plaintext, index, retained)),
            Err(Error::BadMac) => {}
            Err(error) => return Err(error),
        }
    }

    Err(Error::BadMac)
}

pub fn encrypt_to_identity(
    recipient: &Identity,
    ephemeral_secret: &[u8; KEY_LEN],
    iv: &[u8; IV_LEN],
    plaintext: &[u8],
) -> Vec<u8> {
    let secret = x25519_dalek::StaticSecret::from(*ephemeral_secret);
    let eph_public = XPublicKey::from(&secret);
    let shared = secret.diffie_hellman(recipient.x25519()).to_bytes();

    let keys = DerivedKeys::derive(&shared, recipient.hash());

    let mut out = Vec::new();
    out.extend_from_slice(eph_public.as_bytes());
    out.extend_from_slice(&keys.encrypt(plaintext, iv));
    out
}

pub fn encrypt_to_ratchet(
    recipient: &Identity,
    ratchet_public: &[u8; KEY_LEN],
    ephemeral_secret: &[u8; KEY_LEN],
    iv: &[u8; IV_LEN],
    plaintext: &[u8],
) -> Vec<u8> {
    let secret = x25519_dalek::StaticSecret::from(*ephemeral_secret);
    let eph_public = XPublicKey::from(&secret);
    let shared = secret
        .diffie_hellman(&XPublicKey::from(*ratchet_public))
        .to_bytes();

    let keys = DerivedKeys::derive(&shared, recipient.hash());

    let mut out = Vec::new();
    out.extend_from_slice(eph_public.as_bytes());
    out.extend_from_slice(&keys.encrypt(plaintext, iv));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    #[test]
    fn a_key_pair_is_keyed_once_for_any_number_of_tokens() {
        use crate::probe::{Probe, take};

        take(Probe::TokenKeying);
        let keys = DerivedKeys::derive(&[5u8; KEY_LEN], AddressHash::from_bytes([6; 16]));
        for len in [0, 1, 15, 16, 17, 383] {
            let plaintext = vec![0xA5; len];
            let token = keys.encrypt(&plaintext, &[len as u8; IV_LEN]);
            assert_eq!(token.len(), TOKEN_OVERHEAD + (len / 16 + 1) * 16);
            assert_eq!(keys.decrypt(&token).unwrap(), plaintext);
        }
        assert_eq!(take(Probe::TokenKeying), 1);
    }

    #[test]
    fn cached_keys_match_freshly_keyed_primitives() {
        use aes::cipher::KeyIvInit;

        let (secret, salt) = ([5u8; KEY_LEN], AddressHash::from_bytes([6; 16]));
        let mut okm = [0u8; DERIVED_KEY_LEN];
        Hkdf::<Sha256>::new(Some(salt.as_slice()), &secret)
            .expand(&[], &mut okm)
            .unwrap();
        let (iv, plaintext) = ([0x3C; IV_LEN], b"seventeen bytes!!");
        let mut expected = iv.to_vec();
        let mut buf = [0u8; 32];
        expected.extend_from_slice(
            Aes256CbcEnc::new(okm[32..].try_into().unwrap(), (&iv).into())
                .encrypt_padded_b2b::<Pkcs7>(plaintext, &mut buf)
                .unwrap(),
        );
        let mut mac = <HmacSha256 as KeyInit>::new_from_slice(&okm[..32]).unwrap();
        mac.update(&expected);
        expected.extend_from_slice(&mac.finalize().into_bytes());

        assert_eq!(
            DerivedKeys::derive(&secret, salt).encrypt(plaintext, &iv),
            expected
        );
    }

    #[test]
    fn round_trip_through_our_own_code() {
        let recipient = PrivateIdentity::from_secret_bytes(&[7u8; 64]);
        let token = encrypt_to_identity(
            recipient.public(),
            &[9u8; 32],
            &[3u8; IV_LEN],
            b"hello retinue",
        );
        let back = decrypt_to_identity(&recipient, &token).unwrap();
        assert_eq!(back, b"hello retinue");
    }

    #[test]
    fn a_flipped_ciphertext_byte_fails_the_mac() {
        let recipient = PrivateIdentity::from_secret_bytes(&[7u8; 64]);
        let mut token = encrypt_to_identity(
            recipient.public(),
            &[9u8; 32],
            &[3u8; IV_LEN],
            b"hello retinue",
        );
        let n = token.len();
        token[n - MAC_LEN - 1] ^= 0xFF;
        assert!(matches!(
            decrypt_to_identity(&recipient, &token),
            Err(Error::BadMac)
        ));
    }

    #[test]
    fn retained_ratchets_are_tried_until_one_authenticates() {
        let recipient = PrivateIdentity::from_secret_bytes(&[7u8; 64]);
        let current = [11u8; KEY_LEN];
        let public = XPublicKey::from(&x25519_dalek::StaticSecret::from(current));
        let token = encrypt_to_ratchet(
            recipient.public(),
            public.as_bytes(),
            &[9u8; KEY_LEN],
            &[3u8; IV_LEN],
            b"hello retained ratchet",
        );

        let (plaintext, ratchet_id) =
            decrypt_with_ratchets(&recipient, &[[12u8; KEY_LEN], current], &token).unwrap();
        assert_eq!(plaintext, b"hello retained ratchet");
        assert_eq!(ratchet_id, NameHash::of(public.as_bytes()));
    }

    #[test]
    fn an_unknown_ratchet_fails_authentication() {
        let recipient = PrivateIdentity::from_secret_bytes(&[7u8; 64]);
        let public = XPublicKey::from(&x25519_dalek::StaticSecret::from([11u8; KEY_LEN]));
        let token = encrypt_to_ratchet(
            recipient.public(),
            public.as_bytes(),
            &[9u8; KEY_LEN],
            &[3u8; IV_LEN],
            b"not for the retained key",
        );

        assert_eq!(
            decrypt_with_ratchets(&recipient, &[[12u8; KEY_LEN]], &token).unwrap_err(),
            Error::BadMac,
        );
    }
}
