// Copyright 2026 Mark Alan Boykin
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.
// SPDX-License-Identifier: MPL-2.0

//! The wallet acts a station port asks of djinn (dramatis repo plan, D17).
//!
//! Station custody holds no wallet. It builds a station's credential from the
//! station-scoped secrets djinn releases ([`station_salts`]), has djinn sign
//! with the station's control and readings keys ([`StationKeys`]), and asks
//! djinn to sign the station's grant and to revoke it; the wallet's seed and
//! every keypair stay in djinn (dramatis persona document D92, D106). [`StationAuthority`] is that seam, and [`DjinnStationAuthority`] is
//! its one production implementation, over graphshell's custody client.

use std::io;
use std::sync::Arc;

use ostiary::app_admission::{AppId, configured_app_endpoint};
use castellan_client::custody::{
    CustodyRefusal, KeySource, ResidentStatus, StationGrantRequest,
};
use castellan_client::custody_client::{BlockingCustodyClient, CustodyClientError};
use ostiary::declaration::{
    AppDeclaration, CustodyOperation, CustodyUse, NamePattern, SaltPattern, SaltUse,
};
use sporran::station_grant::{SitedStationGrantError, SitedStationGrantRequest};
use personae::carry::{DeviceGrantSet, DeviceId, RemoteAuthRevocationOutcome};

mod sennet;
mod station_keys;
mod tucket;
pub use sennet::ReleasedSennetStation;
pub use station_keys::StationKeys;
pub use tucket::{ReleasedTucketStation, StationCustodyLease, TucketCustodyLease};

/// The application name Signalman connects to djinn as.
pub const SIGNALMAN_APP: &str = "signalman";

/// The wallet namespaces djinn releases as secrets: the Reticulum station
/// and controller roots, a station's storage, and the Tucket and Sennet
/// station seeds (`personae::reticulum`, `tucket`, `sennet`; D106).
const SECRET_NAMESPACES: [&str; 5] = [
    "mere.castellan.reticulum.station/v1",
    "mere.castellan.reticulum.controller/v1",
    "mere/signalman/sited-station-storage/v1/",
    "mere.signalman.tucket.station/v1/",
    "mere.signalman.sennet.station/v1/",
];

/// The wallet namespaces whose keys djinn attests and signs with: a
/// station's control and readings (the readings namespace is this crate's).
const SIGNING_NAMESPACES: [&str; 2] = [
    "mere/signalman/sited-station-control/v1/",
    crate::readings::READINGS_NAMESPACE,
];

/// What Signalman declares on every custody hello (Mere's capability door
/// D24): its status and lock, wallet secrets and signatures from the station
/// namespaces, and the station grant and device revocation djinn performs
/// for it.
pub fn declaration() -> AppDeclaration {
    AppDeclaration {
        routes: vec![NamePattern::exact(castellan_client::custody::CUSTODY_ROUTE)],
        custody: CustodyUse {
            operations: [
                CustodyOperation::Status,
                CustodyOperation::WatchLock,
                CustodyOperation::Release,
                CustodyOperation::Attest,
                CustodyOperation::Sign,
                CustodyOperation::IssueStationGrant,
                CustodyOperation::RevokeDevice,
            ]
            .into(),
            secrets: SECRET_NAMESPACES
                .iter()
                .map(|namespace| SaltUse::wallet(SaltPattern::Prefix((*namespace).into())))
                .collect(),
            acts: SIGNING_NAMESPACES
                .iter()
                .map(|namespace| SaltUse::wallet(SaltPattern::Prefix((*namespace).into())))
                .collect(),
            ..CustodyUse::default()
        },
        ..AppDeclaration::default()
    }
}

/// The salts djinn releases for one station: its Reticulum identity. Its
/// control key signs in djinn and is not released (D106); its readings key
/// is asked for apart ([`DjinnStationAuthority::readings_keys`]), so a
/// station opens whether or not that key is granted.
pub fn station_salts(device_id: DeviceId) -> Vec<Vec<u8>> {
    personae::reticulum::station_salts(device_id.as_uuid().as_bytes()).to_vec()
}

/// The salts a first-owner controller derives from, for one scope.
pub fn controller_salts(controller_scope: &[u8]) -> Vec<Vec<u8>> {
    personae::reticulum::controller_salts(controller_scope).to_vec()
}

/// The wallet acts a station needs, done by the wallet's custodian.
pub trait StationAuthority: Send + Sync {
    /// Sign and record a sited station's narrow grant. The custodian checks
    /// that `issuer_public_key` is its wallet's root.
    fn issue_station_grant(
        &self,
        request: &SitedStationGrantRequest,
        issuer_public_key: [u8; 32],
    ) -> Result<DeviceGrantSet, SitedStationGrantError>;

    /// Revoke one station in the wallet.
    fn revoke_device(&self, device_id: DeviceId) -> io::Result<RemoteAuthRevocationOutcome>;
}

/// djinn, over the custody route. Each call runs on its own thread with its
/// own runtime, so a station's async tasks may call it without nesting
/// runtimes; commissioning and revocation are rare.
#[derive(Clone, Debug)]
pub struct DjinnStationAuthority {
    endpoint: String,
    app: AppId,
    declaration: AppDeclaration,
}

impl Default for DjinnStationAuthority {
    fn default() -> Self {
        Self::at(configured_app_endpoint())
    }
}

impl DjinnStationAuthority {
    /// Release only one device/realm's Tucket seed and its checked attestation.
    pub fn release_tucket(
        &self,
        device_id: DeviceId,
        realm: &str,
    ) -> Result<StationKeys, CustodyClientError> {
        let salt = personae::tucket::station_salt(device_id.as_uuid().as_bytes(), realm)
            .map_err(CustodyClientError::Release)?;
        self.released(vec![salt])
    }

    /// The secrets for `salts`, released by djinn from the wallet.
    fn released(&self, salts: Vec<Vec<u8>>) -> Result<StationKeys, CustodyClientError> {
        let secrets = self.with_client(|client| client.release(KeySource::Wallet, salts))?;
        Ok(StationKeys::new(secrets, self.clone()))
    }
    /// djinn at an explicit first-party endpoint.
    pub fn at(endpoint: impl Into<String>) -> Self {
        Self {
            endpoint: endpoint.into(),
            app: AppId::new(SIGNALMAN_APP),
            declaration: declaration(),
        }
    }

    /// The same authority stating `declaration` on every hello. Djinn asks
    /// the owner once, about the first declaration it sees, so a host that
    /// opens more than custody states all of it here.
    #[must_use]
    pub fn declaring(mut self, declaration: AppDeclaration) -> Self {
        self.declaration = declaration;
        self
    }

    /// What this authority states on every hello.
    #[must_use]
    pub fn declared(&self) -> &AppDeclaration {
        &self.declaration
    }

    /// As a shared trait object, for a lease.
    pub fn shared(self) -> Arc<dyn StationAuthority> {
        Arc::new(self)
    }

    fn with_client<T: Send>(
        &self,
        act: impl FnOnce(&mut BlockingCustodyClient) -> Result<T, CustodyClientError> + Send,
    ) -> Result<T, CustodyClientError> {
        std::thread::scope(|scope| {
            scope
                .spawn(|| {
                    let mut client = BlockingCustodyClient::open_declared_at(
                        &self.endpoint,
                        self.app.clone(),
                        self.declaration.clone(),
                    )?;
                    act(&mut client)
                })
                .join()
                .expect("the custody call thread does not panic")
        })
    }

    /// djinn's status: whether the identity is pending, and where the
    /// wallet's public records live.
    pub fn status(&self) -> Result<ResidentStatus, CustodyClientError> {
        self.with_client(|client| client.status())
    }

    /// The station-scoped keys for `device_id` (D11): its Reticulum identity
    /// released as secrets, its control key signing in djinn (D106).
    pub fn release_station(&self, device_id: DeviceId) -> Result<StationKeys, CustodyClientError> {
        self.released(station_salts(device_id))
    }

    /// The keys that sign `device_id`'s readings in djinn, asked for on
    /// their own: a grant that does not cover the readings key refuses its
    /// attestation and no other call. Nothing is released.
    pub fn readings_keys(
        &self,
        device_id: DeviceId,
    ) -> Result<StationKeys, CustodyClientError> {
        let salt = crate::readings::readings_salt(device_id);
        let attestation = self.with_client(|client| client.attest(KeySource::Wallet, salt))?;
        let master = personae::Ed25519PublicKey::from_bytes(attestation.master())
            .map_err(CustodyClientError::Release)?;
        let none = castellan_client::custody_client::Secrets { master, secrets: Vec::new() };
        Ok(StationKeys::new(none, self.clone()))
    }

    /// The secret for one station-scoped `salt` (a bench head's storage key).
    pub fn release_storage(&self, salt: Vec<u8>) -> Result<StationKeys, CustodyClientError> {
        self.released(vec![salt])
    }

    /// The controller-scoped secrets for `controller_scope`.
    pub fn release_controller(
        &self,
        controller_scope: &[u8],
    ) -> Result<StationKeys, CustodyClientError> {
        self.released(controller_salts(controller_scope))
    }
}

impl StationAuthority for DjinnStationAuthority {
    fn issue_station_grant(
        &self,
        request: &SitedStationGrantRequest,
        issuer_public_key: [u8; 32],
    ) -> Result<DeviceGrantSet, SitedStationGrantError> {
        let request = StationGrantRequest {
            device_id: *request.device_id().as_uuid(),
            station_ed25519_public_key: request.station_ed25519_public_key(),
            label: request.label().to_string(),
            issued_at_ms: request.issued_at_ms(),
            expires_at_ms: request.expires_at_ms(),
        };
        self.with_client(|client| client.issue_station_grant(request, issuer_public_key))
            .map_err(grant_error)
    }

    fn revoke_device(&self, device_id: DeviceId) -> io::Result<RemoteAuthRevocationOutcome> {
        self.with_client(|client| client.revoke_device(device_id))
            .map_err(io::Error::other)
    }
}

fn grant_error(error: CustodyClientError) -> SitedStationGrantError {
    match error {
        CustodyClientError::Refused(CustodyRefusal::Locked | CustodyRefusal::NoWallet) => {
            SitedStationGrantError::WalletLocked
        },
        error if error.is_pending() => SitedStationGrantError::WalletLocked,
        other => SitedStationGrantError::Storage(io::Error::other(other)),
    }
}

#[cfg(test)]
pub(crate) mod test_support {
    //! A wallet that signs in the test process, standing in for djinn. It
    //! records the grant and the roster entry exactly where djinn's castellan
    //! does, so the lease's checks read what a real wallet writes.

    use std::path::{Path, PathBuf};

    use sporran::station_grant::SitedStationGrant;
    use sporran::wallet_grant::upsert_remote_auth_device_record;
    use sporran::{DeviceRoster, load_device_roster, revoke_device_certificates, save_device_grant_set, save_device_roster};
    use personae::{IdentityProvider, InMemoryProvider};

    use super::*;

    pub(crate) struct TestWallet {
        root: PathBuf,
        seed: [u8; 32],
    }

    impl TestWallet {
        pub(crate) fn new(root: &Path, seed: u8) -> Arc<Self> {
            Arc::new(Self {
                root: root.to_path_buf(),
                seed: [seed; 32],
            })
        }

        /// What djinn's custody route releases: the wallet root's keys.
        pub(crate) fn provider(&self) -> InMemoryProvider {
            InMemoryProvider::from_seed(self.seed)
        }
    }

    impl StationAuthority for TestWallet {
        fn issue_station_grant(
            &self,
            request: &SitedStationGrantRequest,
            issuer_public_key: [u8; 32],
        ) -> Result<DeviceGrantSet, SitedStationGrantError> {
            let wallet = self.provider().master_public_key().to_bytes();
            let grant = SitedStationGrant::issue_with(
                &self.root,
                issuer_public_key,
                wallet,
                request.clone(),
                |spec| {
                    let actions: Vec<&str> = spec.scopes.iter().map(String::as_str).collect();
                    // The wallet signs as the device authority and, as the
                    // seed once did, for any persona the grant names.
                    let set = personae::carry::issue_device_grant_set(
                        &self.provider(),
                        |_| Ok::<_, personae::delegation::DelegationError>(self.provider()),
                        spec.device_id,
                        spec.delegatee_pubkey,
                        &actions,
                        &spec.personas,
                        spec.expires_at_ms.unwrap_or(spec.issued_at_ms) - spec.issued_at_ms,
                        spec.issued_at_ms,
                    )
                    .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
                    let grant_ref = save_device_grant_set(&self.root, spec.device_id, &set)?;
                    let mut roster =
                        load_device_roster(&self.root)?.unwrap_or_else(DeviceRoster::new);
                    upsert_remote_auth_device_record(&mut roster, spec, grant_ref);
                    save_device_roster(&self.root, &roster)?;
                    Ok(set)
                },
            )?;
            Ok(grant.signed().clone())
        }

        fn revoke_device(&self, device_id: DeviceId) -> io::Result<RemoteAuthRevocationOutcome> {
            let statements = revoke_device_certificates(
                &self.root,
                &self.provider(),
                |_| Ok::<_, personae::delegation::DelegationError>(self.provider()),
                device_id,
                1,
            )?;
            let mut roster = load_device_roster(&self.root)?.unwrap_or_else(DeviceRoster::new);
            let already_revoked = roster.revoked.contains(&device_id);
            if !already_revoked {
                roster.revoked.push(device_id);
                save_device_roster(&self.root, &roster)?;
            }
            Ok(RemoteAuthRevocationOutcome {
                device_id,
                already_revoked,
                rotated_personas: Vec::new(),
                refreshed_devices: Vec::new(),
                statements,
            })
        }
    }
}

#[cfg(test)]
mod declared_tests {
    use super::*;

    #[test]
    fn an_authority_states_its_own_declaration_unless_given_another() {
        let authority = DjinnStationAuthority::at("nowhere");
        assert_eq!(authority.declared(), &declaration());

        let mut wider = declaration();
        wider.routes.push(NamePattern::exact("another-route"));
        let authority = authority.declaring(wider.clone());
        assert_eq!(authority.declared(), &wider);
    }
}
