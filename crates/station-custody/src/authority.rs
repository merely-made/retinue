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
use signalman_messages::account::{ACCOUNT_NAMESPACE, AccountId};
use signalman_messages::radio::RadioAddress;

mod sennet;
mod station_keys;
mod tucket;
pub use sennet::ReleasedSennetStation;
pub use station_keys::StationKeys;
pub use tucket::{ReleasedTucketStation, StationCustodyLease, TucketCustodyLease};

pub const SIGNALMAN_APP: &str = "signalman";

const CONVERSATION_ROUTES: [&str; 2] = ["reservoir", "mere/conversations"];

const SECRET_NAMESPACES: [&str; 5] = [
    "mere.castellan.reticulum.station/v1",
    "mere.castellan.reticulum.controller/v1",
    "mere/signalman/sited-station-storage/v1/",
    "mere.signalman.tucket.station/v1/",
    "mere.signalman.sennet.station/v1/",
];

const SIGNING_NAMESPACES: [&str; 2] = [
    "mere/signalman/sited-station-control/v1/",
    crate::readings::READINGS_NAMESPACE,
];

pub fn declaration() -> AppDeclaration {
    AppDeclaration {
        routes: std::iter::once(castellan_client::custody::CUSTODY_ROUTE)
            .chain(CONVERSATION_ROUTES)
            .map(NamePattern::exact)
            .collect(),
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
                .chain([SaltUse::persona(SaltPattern::Prefix(ACCOUNT_NAMESPACE.into()))])
                .collect(),
            ..CustodyUse::default()
        },
        ..AppDeclaration::default()
    }
}

pub fn station_salts(device_id: DeviceId) -> Vec<Vec<u8>> {
    personae::reticulum::station_salts(device_id.as_uuid().as_bytes()).to_vec()
}

pub fn controller_salts(controller_scope: &[u8]) -> Vec<Vec<u8>> {
    personae::reticulum::controller_salts(controller_scope).to_vec()
}

pub trait StationAuthority: Send + Sync {
    fn issue_station_grant(
        &self,
        request: &SitedStationGrantRequest,
        issuer_public_key: [u8; 32],
    ) -> Result<DeviceGrantSet, SitedStationGrantError>;

    fn revoke_device(&self, device_id: DeviceId) -> io::Result<RemoteAuthRevocationOutcome>;
}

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
    pub fn release_tucket(
        &self,
        device_id: DeviceId,
        realm: &str,
    ) -> Result<StationKeys, CustodyClientError> {
        let salt = personae::tucket::station_salt(device_id.as_uuid().as_bytes(), realm)
            .map_err(CustodyClientError::Release)?;
        self.released(vec![salt])
    }

    fn released(&self, salts: Vec<Vec<u8>>) -> Result<StationKeys, CustodyClientError> {
        let secrets = self.with_client(|client| client.release(KeySource::Wallet, salts))?;
        Ok(StationKeys::new(secrets, self.clone()))
    }
    pub fn at(endpoint: impl Into<String>) -> Self {
        Self {
            endpoint: endpoint.into(),
            app: AppId::new(SIGNALMAN_APP),
            declaration: declaration(),
        }
    }

    #[must_use]
    pub fn declaring(mut self, declaration: AppDeclaration) -> Self {
        self.declaration = declaration;
        self
    }

    #[must_use]
    pub fn declared(&self) -> &AppDeclaration {
        &self.declaration
    }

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

    pub fn status(&self) -> Result<ResidentStatus, CustodyClientError> {
        self.with_client(|client| client.status())
    }

    pub fn release_station(&self, device_id: DeviceId) -> Result<StationKeys, CustodyClientError> {
        self.released(station_salts(device_id))
    }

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

    /// The person's own signed claim to a station address.
    pub fn claim_account(
        &self,
        account: AccountId,
    ) -> Result<insigne::DerivedKeyAttestation, CustodyClientError> {
        self.with_client(|client| client.attest(KeySource::Persona, account.salt()))
    }

    /// The person's word that a stock radio is theirs.
    pub fn claim_radio(
        &self,
        radio: &RadioAddress,
    ) -> Result<insigne::DerivedKeyAttestation, CustodyClientError> {
        self.with_client(|client| client.attest(KeySource::Persona, radio.salt()))
    }

    pub fn release_storage(&self, salt: Vec<u8>) -> Result<StationKeys, CustodyClientError> {
        self.released(vec![salt])
    }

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

    #[test]
    fn claiming_an_account_is_declared_and_releases_no_secret() {
        use ostiary::declaration::SaltSource;
        let covers = |uses: &[SaltUse], salt: &[u8]| {
            uses.iter().any(|used| {
                used.source == SaltSource::Persona
                    && matches!(&used.name, SaltPattern::Prefix(named) if salt.starts_with(named.as_bytes()))
            })
        };
        let custody = declaration().custody;
        for salt in [
            AccountId([7; 16]).salt(),
            RadioAddress::Meshtastic(7).salt(),
            RadioAddress::MeshCore([7; 32]).salt(),
        ] {
            assert!(covers(&custody.acts, &salt));
            assert!(!covers(&custody.secrets, &salt));
        }
    }
}
