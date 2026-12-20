use std::fmt;
use std::sync::Arc;

use insigne::{CheckFault, DerivedKeyAttestation};
use p2panda_core::cbor::{decode_cbor_strict, encode_cbor};
use personae::carry::DeviceId;
use personae::{IdentityError, IdentityProvider};

pub(crate) const READINGS_NAMESPACE: &str = "mere/signalman/station-readings/v1/";

pub(crate) fn readings_salt(device_id: DeviceId) -> Vec<u8> {
    [READINGS_NAMESPACE.as_bytes(), device_id.as_uuid().as_bytes()].concat()
}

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

    pub const fn device_id(&self) -> DeviceId {
        self.device_id
    }

    pub fn public_key(&self) -> [u8; 32] {
        self.public_key
    }

    pub fn attestation(&self) -> Result<Vec<u8>, ReadingKeyError> {
        encode_cbor(&self.attestation).map_err(|_| ReadingKeyError::Malformed)
    }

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

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ReadingKeyError {
    Malformed,
    InvalidAttestation(CheckFault),
    IssuerMismatch,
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
        let credential =
            SitedStationCredential::derive_for_device(Arc::new(wallet(0x5a)), device_id).unwrap();
        assert_eq!(credential.issuer_public_key(), issuer);
        verify_reading_key(&signed.attestation, &signed.key, issuer, device_id).unwrap();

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

        let salt = readings_salt(device_id);
        assert!(salt.starts_with(READINGS_NAMESPACE.as_bytes()));
        let declared = SaltUse::wallet(SaltPattern::Prefix(READINGS_NAMESPACE.into()));
        assert!(declaration().custody.acts.contains(&declared));
        let released = station_salts(device_id);
        assert!(!released.is_empty());
        assert!(released.iter().all(|other| !other.starts_with(READINGS_NAMESPACE.as_bytes())));
    }
}
