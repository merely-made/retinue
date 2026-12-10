// Copyright 2026 Mark Alan Boykin
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.
// SPDX-License-Identifier: MPL-2.0

//! A station's wallet keys as djinn serves them (dramatis persona document
//! D106): Reticulum identities, storage keys and the Tucket and Sennet seeds
//! arrive as released secrets; the control and readings keys are attested
//! and sign in djinn. Nothing here holds a keypair (D92).

use super::*;
use castellan_client::custody_client::Secrets;
use insigne::DerivedKeyAttestation;
use personae::{Ed25519Keypair, Ed25519PublicKey, IdentityError, IdentityProvider};
use zeroize::Zeroizing;

/// The secrets one release returned, and djinn for the keys that sign there.
pub struct StationKeys {
    secrets: Secrets,
    authority: DjinnStationAuthority,
}

impl StationKeys {
    pub(super) fn new(secrets: Secrets, authority: DjinnStationAuthority) -> Self {
        Self { secrets, authority }
    }

    /// Whether every one of `salts` was released.
    pub fn holds(&self, salts: &[Vec<u8>]) -> bool {
        salts
            .iter()
            .all(|salt| self.secrets.secrets.iter().any(|(held, _)| held == salt))
    }
}

impl IdentityProvider for StationKeys {
    fn master_public_key(&self) -> Ed25519PublicKey {
        self.secrets.master
    }

    fn derive_keypair(&self, _salt: &[u8]) -> Result<Ed25519Keypair, IdentityError> {
        Err(IdentityError::DerivationFailed(
            "custody hands out no keypair; sign in djinn or ask for a secret".into(),
        ))
    }

    fn attest_derived_key(&self, salt: &[u8]) -> Result<DerivedKeyAttestation, IdentityError> {
        self.authority
            .with_client(|client| client.attest(KeySource::Wallet, salt.to_vec()))
            .map_err(refused)
    }

    fn derived_public_key(&self, salt: &[u8]) -> Result<Ed25519PublicKey, IdentityError> {
        Ed25519PublicKey::from_bytes(self.attest_derived_key(salt)?.derived())
    }

    fn sign_derived(
        &self,
        salt: &[u8],
        message: &[u8],
    ) -> Result<([u8; 32], [u8; 64]), IdentityError> {
        let (key, signature) = self
            .authority
            .with_client(|client| client.sign(KeySource::Wallet, salt.to_vec(), message.to_vec()))
            .map_err(refused)?;
        let signature = <[u8; 64]>::try_from(signature.as_slice()).map_err(|_| {
            IdentityError::DerivationFailed("djinn's signature is not 64 bytes".into())
        })?;
        Ok((key, signature))
    }

    fn derive_secret(&self, salt: &[u8]) -> Result<Zeroizing<[u8; 32]>, IdentityError> {
        self.secrets
            .secrets
            .iter()
            .find(|(held, _)| held == salt)
            .map(|(_, secret)| secret.clone())
            .ok_or_else(|| IdentityError::DerivationFailed("that secret was not released".into()))
    }
}

fn refused(error: CustodyClientError) -> IdentityError {
    if error.is_pending() || matches!(error, CustodyClientError::Refused(CustodyRefusal::Locked)) {
        IdentityError::Locked
    } else {
        IdentityError::DerivationFailed(error.to_string())
    }
}
