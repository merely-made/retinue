// Copyright 2026 Mark Alan Boykin
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.
// SPDX-License-Identifier: MPL-2.0

//! A reading with its station's signature (station route plan, SR2).
//!
//! The station signs a labelled, canonical CBOR record of what it recorded:
//! its own name, the board, the board's boot, sequence and uptime, and the
//! values. The record travels with the signature, the key and an opaque proof
//! of whose key it is. This crate checks the signature; whoever knows the
//! owner checks the proof.

use std::fmt;

use ed25519_dalek::{Signature, VerifyingKey};
use serde::{Deserialize, Serialize};

use crate::station::{BoardId, Measure, Reading};

/// What a signature is made over, before the record: no other signed format
/// of the station's begins this way.
pub const READING_CONTEXT: &[u8] = b"mere/signalman/station-reading/v1\0";
const SCHEMA: &str = "station.reading/v1";

/// Signs readings with one station's readings key.
pub trait ReadingSigner: Send + Sync {
    /// The Ed25519 public key the signatures verify against.
    fn key(&self) -> [u8; 32];
    /// Proof of whose key this is, carried beside every reading and not read
    /// here.
    fn attestation(&self) -> Vec<u8>;
    /// An Ed25519 signature over exactly `message`, or why its holder
    /// refused ([`SealError::Refused`]).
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

/// Why a signed reading is not one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SealError {
    /// Not one canonical item of the expected shape.
    Malformed(String),
    /// The key is not an Ed25519 public key.
    BadKey,
    /// The signature does not cover this record under this key.
    BadSignature,
    /// The record is not a station reading.
    WrongSchema(String),
    /// The signer refused: its key is held elsewhere and was not reached.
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

/// A reading as it travels: the signed record and what verifies it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SignedReading {
    /// Canonical CBOR; the signature covers [`READING_CONTEXT`] then this.
    pub record: Vec<u8>,
    pub key: [u8; 32],
    pub signature: [u8; 64],
    /// The signer's proof of whose key it is.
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

    /// Checks the signature, then reads the record strictly: the station
    /// that recorded it and the reading.
    ///
    /// # Errors
    /// When the key or signature is not valid for this record, or the record
    /// is not one canonical station reading.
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

    /// One canonical CBOR item holding the record, key, signature and proof.
    ///
    /// # Errors
    /// When the item cannot be encoded.
    pub fn to_bytes(&self) -> Result<Vec<u8>, SealError> {
        chirograph::wire::encode(&Wire {
            record: self.record.clone(),
            key: self.key.to_vec(),
            signature: self.signature.to_vec(),
            attestation: self.attestation.clone(),
        })
        .map_err(malformed)
    }

    /// Reads [`to_bytes`](Self::to_bytes) back. It checks shape only; call
    /// [`open`](Self::open) to check the signature.
    ///
    /// # Errors
    /// When the bytes are not that one canonical item.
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
