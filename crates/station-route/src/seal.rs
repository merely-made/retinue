use std::fmt;

use ed25519_dalek::{Signature, VerifyingKey};
use serde::{Deserialize, Serialize};

use crate::station::{BoardId, Measure, Reading};

pub const READING_CONTEXT: &[u8] = b"mere/signalman/station-reading/v1\0";
const SCHEMA: &str = "station.reading/v1";

pub trait ReadingSigner: Send + Sync {
    fn key(&self) -> [u8; 32];
    fn attestation(&self) -> Vec<u8>;
    fn sign(&self, message: &[u8]) -> Result<[u8; 64], SealError>;
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Record {
    schema: String,
    station: String,
    board: String,
    boot: u64,
    sequence: u64,
    uptime_ms: u64,
    measures: Vec<(String, f64, String)>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Wire {
    #[serde(with = "serde_bytes")]
    record: Vec<u8>,
    #[serde(with = "serde_bytes")]
    key: Vec<u8>,
    #[serde(with = "serde_bytes")]
    signature: Vec<u8>,
    #[serde(with = "serde_bytes")]
    attestation: Vec<u8>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SealError {
    Malformed(String),
    BadKey,
    BadSignature,
    WrongSchema(String),
    Refused(String),
}

impl fmt::Display for SealError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Malformed(error) => write!(f, "malformed signed reading: {error}"),
            Self::BadKey => f.write_str("the signing key is not an Ed25519 public key"),
            Self::BadSignature => f.write_str("the signature does not cover this reading"),
            Self::WrongSchema(schema) => write!(f, "{schema} is not {SCHEMA}"),
            Self::Refused(error) => write!(f, "the readings key did not sign: {error}"),
        }
    }
}

impl std::error::Error for SealError {}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SignedReading {
    pub record: Vec<u8>,
    pub key: [u8; 32],
    pub signature: [u8; 64],
    pub attestation: Vec<u8>,
}

fn malformed(error: impl fmt::Display) -> SealError {
    SealError::Malformed(error.to_string())
}

fn message(record: &[u8]) -> Vec<u8> {
    [READING_CONTEXT, record].concat()
}

impl SignedReading {
    pub(crate) fn seal(
        station: &str,
        reading: &Reading,
        signer: &dyn ReadingSigner,
    ) -> Result<Self, SealError> {
        let record = chirograph::wire::encode(&Record {
            schema: SCHEMA.into(),
            station: station.into(),
            board: reading.board.0.clone(),
            boot: reading.boot,
            sequence: reading.sequence,
            uptime_ms: reading.uptime_ms,
            measures: reading
                .measures
                .iter()
                .map(|m| (m.name.clone(), m.value, m.unit.clone()))
                .collect(),
        })
        .map_err(malformed)?;
        Ok(Self {
            signature: signer.sign(&message(&record))?,
            key: signer.key(),
            attestation: signer.attestation(),
            record,
        })
    }

    pub fn open(&self) -> Result<(String, Reading), SealError> {
        let key = VerifyingKey::from_bytes(&self.key).map_err(|_| SealError::BadKey)?;
        key.verify_strict(&message(&self.record), &Signature::from_bytes(&self.signature))
            .map_err(|_| SealError::BadSignature)?;
        let record: Record = chirograph::wire::decode(&self.record).map_err(malformed)?;
        if record.schema != SCHEMA {
            return Err(SealError::WrongSchema(record.schema));
        }
        Ok((
            record.station,
            Reading {
                board: BoardId(record.board),
                boot: record.boot,
                sequence: record.sequence,
                uptime_ms: record.uptime_ms,
                measures: record
                    .measures
                    .into_iter()
                    .map(|(name, value, unit)| Measure { name, value, unit })
                    .collect(),
            },
        ))
    }

    pub fn to_bytes(&self) -> Result<Vec<u8>, SealError> {
        chirograph::wire::encode(&Wire {
            record: self.record.clone(),
            key: self.key.to_vec(),
            signature: self.signature.to_vec(),
            attestation: self.attestation.clone(),
        })
        .map_err(malformed)
    }

    pub fn from_bytes(bytes: &[u8]) -> Result<Self, SealError> {
        let wire: Wire = chirograph::wire::decode(bytes).map_err(malformed)?;
        Ok(Self {
            record: wire.record,
            key: wire.key.try_into().map_err(|_| malformed("key is not 32 bytes"))?,
            signature: wire
                .signature
                .try_into()
                .map_err(|_| malformed("signature is not 64 bytes"))?,
            attestation: wire.attestation,
        })
    }
}
