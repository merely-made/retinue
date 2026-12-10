// Copyright 2026 Mark Alan Boykin
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.
// SPDX-License-Identifier: MPL-2.0

//! A sited station's readings key (station route plan, SR2, D4).
//!
//! One Personae child per station, for signing the readings the station
//! records and nothing else. The master's attestation of that child travels
//! beside each reading, so whoever knows the owner's wallet key can check
//! that a signing key belongs to this station without holding any secret.
//!
//! It is no part of the station's credential (D6): djinn releases it in a
//! call of its own, so a grant that does not reach the readings namespace
//! costs the station its route and nothing else.

use std::fmt;
use std::sync::Arc;

use insigne::{CheckFault, DerivedKeyAttestation};
use p2panda_core::cbor::{decode_cbor_strict, encode_cbor};
use personae::carry::DeviceId;
use personae::{IdentityError, IdentityProvider};

/// The wallet namespace readings keys are derived under.
pub(crate) const READINGS_NAMESPACE: &str = "mere/signalman/station-readings/v1/";

/// The salt of the readings key of the station with this device id.
pub(crate) fn readings_salt(device_id: DeviceId) -> Vec<u8> {
    [READINGS_NAMESPACE.as_bytes(), device_id.as_uuid().as_bytes()].concat()
}

/// Signs the readings one station records, where `keys` holds the key: in
/// djinn for a real station (dramatis persona document D106).
#[derive(Clone)]
pub struct SitedStationReadingSigner {
    device_id: DeviceId,
    public_key: [u8; 32],
    attestation: DerivedKeyAttestation,
    keys: Arc<dyn IdentityProvider>,
}

impl fmt::Debug for SitedStationReadingSigner {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SitedStationReadingSigner")
            .field("device_id", &self.device_id)
            .field("public_key", &self.public_key())
            .finish_non_exhaustive()
    }
}

impl SitedStationReadingSigner {
    /// The readings key of station `device_id`, from a provider holding it:
    /// what [`crate::DjinnStationAuthority::readings_keys`] returns, or a
    /// wallet in tests.
    ///
    /// # Errors
    /// When the provider does not hold that key or cannot attest it.
    pub fn derive(
        provider: Arc<dyn IdentityProvider>,
        device_id: DeviceId,
    ) -> Result<Self, IdentityError> {
        let attestation = provider.attest_derived_key(&readings_salt(device_id))?;
        Ok(Self {
            device_id,
            public_key: *attestation.derived(),
            attestation,
            keys: provider,
        })
    }

    /// The station this key signs for.
    pub const fn device_id(&self) -> DeviceId {
        self.device_id
    }

    /// The Ed25519 public key its signatures verify against.
    pub fn public_key(&self) -> [u8; 32] {
        self.public_key
    }

    /// The master's attestation of this key, as it travels beside a reading.
    ///
    /// # Errors
    /// When the attestation cannot be encoded.
    pub fn attestation(&self) -> Result<Vec<u8>, ReadingKeyError> {
        encode_cbor(&self.attestation).map_err(|_| ReadingKeyError::Malformed)
    }

    /// An Ed25519 signature over exactly `message`.
    ///
    /// # Errors
    /// When the key's holder refuses or signs with another key.
    pub fn sign(&self, message: &[u8]) -> Result<[u8; 64], IdentityError> {
        let (key, signature) = self.keys.sign_derived(&readings_salt(self.device_id), message)?;
        if key != self.public_key {
            return Err(IdentityError::DerivationFailed(
                "the readings key's holder signed with another key".into(),
            ));
        }
        Ok(signature)
    }
}

/// Why a key is not the readings key of the station it was offered for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ReadingKeyError {
    /// The attestation is not one strictly encoded item.
    Malformed,
    /// The attestation does not hold for this station's readings key; the
    /// fault says which step of the check failed.
    InvalidAttestation(CheckFault),
    /// The attestation is by another wallet.
    IssuerMismatch,
    /// The attestation is of another key.
    KeyMismatch,
}

impl fmt::Display for ReadingKeyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Malformed => f.write_str("the readings key attestation is malformed"),
            Self::InvalidAttestation(fault) => {
                write!(f, "the readings key attestation does not hold: {fault:?}")
            },
            Self::IssuerMismatch => f.write_str("the readings key was attested by another wallet"),
            Self::KeyMismatch => f.write_str("the attestation is of another key"),
        }
    }
}

impl std::error::Error for ReadingKeyError {}

/// Checks that `key` is the readings key of station `device_id` under the
/// wallet whose public key is `issuer`, from the attestation carried beside a
/// signed reading. It does not check any reading's signature.
///
/// # Errors
/// When the attestation is malformed, does not hold for that station's
/// readings key, is by another wallet, or is of another key.
pub fn verify_reading_key(
    attestation: &[u8],
    key: &[u8; 32],
    issuer: [u8; 32],
    device_id: DeviceId,
) -> Result<(), ReadingKeyError> {
    let attestation: DerivedKeyAttestation =
        decode_cbor_strict(attestation).map_err(|_| ReadingKeyError::Malformed)?;
    let checked = attestation
        .check(&readings_salt(device_id))
        .map_err(ReadingKeyError::InvalidAttestation)?;
    if checked.master() != &issuer {
        return Err(ReadingKeyError::IssuerMismatch);
    }
    if checked.derived() != key {
        return Err(ReadingKeyError::KeyMismatch);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use ostiary::declaration::{SaltPattern, SaltUse};
    use personae::InMemoryProvider;
    use station_route::{
        BoardId, Cadence, Measure, Reading, ReadingSigner, SealError, StationConfig, StationRoute,
    };

    use super::*;
    use crate::SitedStationCredential;
    use crate::authority::{declaration, station_salts};

    /// The glue a station's host writes: the readings key as a route's signer.
    struct Signer(SitedStationReadingSigner);

    impl ReadingSigner for Signer {
        fn key(&self) -> [u8; 32] {
            self.0.public_key()
        }

        fn attestation(&self) -> Vec<u8> {
            self.0.attestation().unwrap()
        }

        fn sign(&self, message: &[u8]) -> Result<[u8; 64], SealError> {
            self.0.sign(message).map_err(|error| SealError::Refused(error.to_string()))
        }
    }

    fn wallet(seed: u8) -> InMemoryProvider {
        InMemoryProvider::from_seed([seed; 32])
    }

    fn readings(seed: u8, device_id: DeviceId) -> SitedStationReadingSigner {
        SitedStationReadingSigner::derive(Arc::new(wallet(seed)), device_id).unwrap()
    }

    fn issuer(seed: u8) -> [u8; 32] {
        wallet(seed).master_public_key().to_bytes()
    }

    #[test]
    fn a_recorded_reading_verifies_and_its_key_chains_to_the_wallet() {
        let device_id = DeviceId::new();
        let signer = readings(0x5a, device_id);
        let station =
            StationRoute::signed(StationConfig::new("home"), Arc::new(Signer(signer))).unwrap();
        let board = BoardId("v4-a".into());
        station.add_board(board.clone(), "Heltec V4 A", Cadence::from_secs(300).unwrap());
        let reading = Reading {
            board: board.clone(),
            boot: 7,
            sequence: 1,
            uptime_ms: 1000,
            measures: vec![Measure::new("Noise floor", -112.0, "dBm")],
        };
        station.record(reading.clone()).unwrap();

        let signed = station.latest_signed(&board).unwrap();
        assert_eq!(signed.open().unwrap(), ("home".to_string(), reading));
        assert_eq!(signed.key, readings(0x5a, device_id).public_key());
        let issuer = issuer(0x5a);
        // The credential names the same wallet a verifier checks against.
        let credential =
            SitedStationCredential::derive_for_device(Arc::new(wallet(0x5a)), device_id).unwrap();
        assert_eq!(credential.issuer_public_key(), issuer);
        verify_reading_key(&signed.attestation, &signed.key, issuer, device_id).unwrap();

        // The same proof offered for another station, wallet or key.
        assert!(matches!(
            verify_reading_key(&signed.attestation, &signed.key, issuer, DeviceId::new()),
            Err(ReadingKeyError::InvalidAttestation(_))
        ));
        let stranger = readings(0x5b, device_id);
        assert_eq!(
            verify_reading_key(&signed.attestation, &signed.key, self::issuer(0x5b), device_id),
            Err(ReadingKeyError::IssuerMismatch)
        );
        assert_eq!(
            verify_reading_key(
                &signed.attestation,
                &stranger.public_key(),
                issuer,
                device_id
            ),
            Err(ReadingKeyError::KeyMismatch)
        );
        let cut = &signed.attestation[..signed.attestation.len() - 1];
        assert_eq!(
            verify_reading_key(cut, &signed.key, issuer, device_id),
            Err(ReadingKeyError::Malformed)
        );
    }

    #[test]
    fn the_readings_key_is_one_station_s_and_no_other_key_of_its() {
        let device_id = DeviceId::new();
        let first = readings(0x5a, device_id);
        let key = first.public_key();
        assert_eq!(key, readings(0x5a, device_id).public_key());
        assert_ne!(key, readings(0x5a, DeviceId::new()).public_key());
        assert_eq!(first.device_id(), device_id);

        // Its namespace is declared, and no salt of the station's one release
        // falls under it: opening a station never asks for the readings key.
        let salt = readings_salt(device_id);
        assert!(salt.starts_with(READINGS_NAMESPACE.as_bytes()));
        let declared = SaltUse::wallet(SaltPattern::Prefix(READINGS_NAMESPACE.into()));
        assert!(declaration().custody.acts.contains(&declared));
        let released = station_salts(device_id);
        assert!(!released.is_empty());
        assert!(released.iter().all(|other| !other.starts_with(READINGS_NAMESPACE.as_bytes())));
    }
}
