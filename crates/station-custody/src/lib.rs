#![forbid(unsafe_code)]


use std::fmt;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use outrider::LxmfPayload;
use sporran::station_grant::{SitedStationGrant, SitedStationGrantError, SitedStationGrantRequest};
use personae::carry::{DeviceId, RemoteAuthRevocationOutcome};
use personae::reticulum::{ReticulumControllerMaterial, ReticulumStationMaterial};
use personae::{IdentityError, IdentityProvider, SealedRecordStorage};
use postilion::control::first_owner::{
    ClaimOutcome, ClaimPlan, FirstOwnerController, FirstOwnerError, FirstOwnerExchange,
};
use postilion::control::verified::{
    ControlClient, ControlClientError, ControlExchange, VerifiedStatus,
};
use postilion::{Event, Sent, Station, StationConfig};
use radio_hand::control::NodeId;
use retinue::hash::AddressHash;
use retinue::identity::{Identity, PrivateIdentity};
use signalman_messages::account::Account;
use tokio::sync::Mutex;
use zeroize::Zeroize;

mod authority;
mod control;
mod head;
mod lease;
pub mod lifecycle;
mod readings;

pub use authority::{
    DjinnStationAuthority, ReleasedSennetStation, ReleasedTucketStation, SIGNALMAN_APP, declaration,
    StationAuthority, StationCustodyLease, StationKeys, TucketCustodyLease, controller_salts,
    station_salts,
};
pub use control::{
    SITED_STATION_CONTROL_ACK_TITLE, SITED_STATION_CONTROL_TITLE, SitedStationControl,
    SitedStationControlAck, SitedStationControlError, SitedStationControlReceiver,
    SitedStationControlResult, SitedStationControlSigner,
};
pub use head::{RunningSitedStationHead, SitedStationHead, SitedStationHeadError};
pub use lease::{SitedStationLease, SitedStationLeaseError};
pub use readings::{ReadingKeyError, SitedStationReadingSigner, verify_reading_key};

struct FirstOwnerCredential {
    identity: PrivateIdentity,
}

impl FirstOwnerCredential {
    fn derive(
        provider: &dyn IdentityProvider,
        controller_scope: &[u8],
    ) -> Result<Self, IdentityError> {
        let material = ReticulumControllerMaterial::derive(provider, controller_scope)?;
        let mut secret = material.secret_bytes();
        let identity = PrivateIdentity::from_secret_bytes(&secret);
        secret.zeroize();
        Ok(Self { identity })
    }

    async fn claim<C>(
        &self,
        controller: &mut FirstOwnerController<C>,
        plan: ClaimPlan,
    ) -> Result<ClaimOutcome, FirstOwnerError<C::Error>>
    where
        C: FirstOwnerExchange,
    {
        controller.claim(&self.identity, plan).await
    }

    async fn status<C>(
        &self,
        carrier: C,
        node: NodeId,
        counter: u64,
    ) -> Result<VerifiedStatus, ControlClientError<C::Error>>
    where
        C: ControlExchange,
    {
        ControlClient::new(carrier, &self.identity, node)
            .status(counter)
            .await
    }
}

pub enum ControllerStatusError<E> {
    Identity(IdentityError),
    Status(ControlClientError<E>),
}

impl<E: fmt::Debug> fmt::Debug for ControllerStatusError<E> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Identity(_) => f
                .debug_tuple("ControllerStatusError")
                .field(&"identity")
                .finish(),
            Self::Status(error) => f.debug_tuple("ControllerStatusError").field(error).finish(),
        }
    }
}

impl<E: fmt::Debug> fmt::Display for ControllerStatusError<E> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Identity(_) => {
                f.write_str("first-owner controller credential could not be derived")
            },
            Self::Status(error) => write!(f, "signed status exchange failed: {error}"),
        }
    }
}

impl<E> std::error::Error for ControllerStatusError<E> where E: fmt::Debug + 'static {}

pub async fn first_owner_status<C>(
    provider: &dyn IdentityProvider,
    controller_scope: &[u8],
    carrier: C,
    node: NodeId,
    counter: u64,
) -> Result<VerifiedStatus, ControllerStatusError<C::Error>>
where
    C: ControlExchange,
{
    FirstOwnerCredential::derive(provider, controller_scope)
        .map_err(ControllerStatusError::Identity)?
        .status(carrier, node, counter)
        .await
        .map_err(ControllerStatusError::Status)
}

pub enum FirstOwnerCredentialError<E> {
    Identity(IdentityError),
    Claim(FirstOwnerError<E>),
}

impl<E> fmt::Debug for FirstOwnerCredentialError<E> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let kind = match self {
            Self::Identity(_) => "identity",
            Self::Claim(_) => "claim",
        };
        f.debug_tuple("FirstOwnerCredentialError")
            .field(&kind)
            .finish()
    }
}

impl<E> fmt::Display for FirstOwnerCredentialError<E> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Identity(_) => {
                f.write_str("first-owner controller credential could not be derived")
            },
            Self::Claim(_) => f.write_str("first-owner claim workflow failed"),
        }
    }
}

impl<E> std::error::Error for FirstOwnerCredentialError<E> where E: fmt::Debug + 'static {}

pub fn first_owner_controller_fingerprint(
    provider: &dyn IdentityProvider,
    controller_scope: &[u8],
) -> Result<AddressHash, IdentityError> {
    Ok(FirstOwnerCredential::derive(provider, controller_scope)?
        .identity
        .public()
        .hash())
}

pub async fn claim_first_owner<C>(
    provider: &dyn IdentityProvider,
    controller_scope: &[u8],
    controller: &mut FirstOwnerController<C>,
    plan: ClaimPlan,
) -> Result<ClaimOutcome, FirstOwnerCredentialError<C::Error>>
where
    C: FirstOwnerExchange,
{
    FirstOwnerCredential::derive(provider, controller_scope)
        .map_err(FirstOwnerCredentialError::Identity)?
        .claim(controller, plan)
        .await
        .map_err(FirstOwnerCredentialError::Claim)
}

#[derive(Clone, Debug)]
pub struct SitedStationCredential {
    identity: PrivateIdentity,
    issuer_public_key: [u8; 32],
    control_signer: SitedStationControlSigner,
}

impl SitedStationCredential {
    fn derive(provider: Arc<dyn IdentityProvider>, device_id: DeviceId) -> Result<Self, IdentityError> {
        let material = ReticulumStationMaterial::derive(&provider, device_id.as_uuid().as_bytes())?;
        let mut secret = material.secret_bytes();
        let identity = PrivateIdentity::from_secret_bytes(&secret);
        secret.zeroize();
        Ok(Self {
            identity,
            issuer_public_key: provider.master_public_key().to_bytes(),
            control_signer: SitedStationControlSigner::derive(&provider, device_id)?,
        })
    }

    pub fn derive_for_device(
        provider: Arc<dyn IdentityProvider>,
        device_id: DeviceId,
    ) -> Result<Self, IdentityError> {
        Self::derive(provider, device_id)
    }

    pub fn public_identity(&self) -> &Identity {
        self.identity.public()
    }

    /// The station accepts the person's claim to it.
    pub fn account(&self, claimed: insigne::DerivedKeyAttestation) -> Result<Account, String> {
        Account::link(&self.identity, claimed)
    }

    pub fn control_signer(&self) -> &SitedStationControlSigner {
        &self.control_signer
    }

    pub const fn issuer_public_key(&self) -> [u8; 32] {
        self.issuer_public_key
    }

    pub fn device_id(&self) -> DeviceId {
        self.control_signer.device_id()
    }

    pub fn provision_head(
        &self,
        storage: SealedRecordStorage,
        record_path: impl AsRef<Path>,
    ) -> Result<SitedStationHead, SitedStationHeadError> {
        SitedStationHead::provision(
            storage,
            record_path,
            self.device_id(),
            self.identity.clone(),
        )
    }

    fn station_config(&self, port: impl Into<String>, name: impl Into<String>) -> StationConfig {
        StationConfig::new(port, name, self.identity.clone())
    }

    pub fn issue_remote_auth_grant(
        &self,
        authority: &dyn StationAuthority,
        device_id: DeviceId,
        label: impl Into<String>,
        issued_at_ms: u64,
        expires_at_ms: u64,
    ) -> Result<SitedStationGrant, SitedStationGrantError> {
        let request = SitedStationGrantRequest::new(
            device_id,
            *self.public_identity().ed25519_bytes(),
            label,
            issued_at_ms,
            expires_at_ms,
        )?;
        SitedStationGrant::from_signed(
            authority.issue_station_grant(&request, self.issuer_public_key)?,
        )
    }

    pub fn acquire_lease(
        &self,
        data_root: &Path,
        device_id: DeviceId,
        now_ms: u64,
        authority: Arc<dyn StationAuthority>,
    ) -> Result<SitedStationLease, SitedStationLeaseError> {
        SitedStationLease::acquire(
            data_root,
            device_id,
            *self.public_identity().ed25519_bytes(),
            now_ms,
            authority,
        )
    }

    pub async fn open_station(
        &self,
        data_root: &Path,
        device_id: DeviceId,
        port: impl Into<String>,
        name: impl Into<String>,
        authority: Arc<dyn StationAuthority>,
    ) -> Result<SitedStation, SitedStationError> {
        let now_ms = unix_time_ms()?;
        let lease = self.acquire_lease(data_root, device_id, now_ms, authority)?;
        let station = Station::open(self.station_config(port, name))
            .await
            .map_err(SitedStationError::Station)?;
        let after_open_ms = unix_time_ms()?;
        lease.authorize_at(after_open_ms)?;
        let usable_at_ms = unix_time_ms()?;
        lease.accepted_expiry_at(usable_at_ms)?;
        Ok(SitedStation::new(station, lease))
    }
}

pub struct SitedStation {
    station: Arc<Mutex<Option<Station>>>,
    lease: SitedStationLease,
    watchdog: tokio::task::JoinHandle<()>,
}

impl SitedStation {
    fn new(station: Station, lease: SitedStationLease) -> Self {
        let station = Arc::new(Mutex::new(Some(station)));
        let watchdog = tokio::spawn(watch_station_lease(lease.clone(), Arc::clone(&station)));
        Self {
            station,
            lease,
            watchdog,
        }
    }

    pub fn lease(&self) -> &SitedStationLease {
        &self.lease
    }

    pub async fn address(&self) -> Result<AddressHash, SitedStationError> {
        self.authorize_now()?;
        let station = self.station.lock().await;
        Ok(station
            .as_ref()
            .ok_or(SitedStationError::Stopped)?
            .address())
    }

    pub async fn announce(&self) -> Result<(), SitedStationError> {
        self.authorize_now()?;
        let station = self.station.lock().await;
        station
            .as_ref()
            .ok_or(SitedStationError::Stopped)?
            .announce();
        Ok(())
    }

    pub async fn send_text(
        &self,
        prefix: &str,
        body: &str,
        patience: Duration,
    ) -> Result<Sent, SitedStationError> {
        let (now_ms, expires_at_ms) = self.authorize_now()?;
        let window = remaining_window(now_ms, expires_at_ms);
        let result = {
            let station = self.station.lock().await;
            let station = station.as_ref().ok_or(SitedStationError::Stopped)?;
            tokio::time::timeout(window, station.send_text(prefix, body, patience)).await
        };
        match result {
            Ok(result) => result.map_err(SitedStationError::Station),
            Err(_) => self.stop_after_deadline().await,
        }
    }

    pub async fn send_payload(
        &self,
        prefix: &str,
        payload: &LxmfPayload,
        patience: Duration,
    ) -> Result<Sent, SitedStationError> {
        let (now_ms, expires_at_ms) = self.authorize_now()?;
        let window = remaining_window(now_ms, expires_at_ms);
        let result = {
            let station = self.station.lock().await;
            let station = station.as_ref().ok_or(SitedStationError::Stopped)?;
            tokio::time::timeout(window, station.send_payload(prefix, payload, patience)).await
        };
        match result {
            Ok(result) => result.map_err(SitedStationError::Station),
            Err(_) => self.stop_after_deadline().await,
        }
    }

    pub async fn send_control(
        &self,
        prefix: &str,
        control: &SitedStationControl,
        patience: Duration,
    ) -> Result<Sent, SitedStationError> {
        self.send_control_bytes(
            prefix,
            SITED_STATION_CONTROL_TITLE,
            &control.to_bytes()?,
            patience,
        )
        .await
    }

    pub async fn send_control_ack(
        &self,
        prefix: &str,
        acknowledgement: &SitedStationControlAck,
        patience: Duration,
    ) -> Result<Sent, SitedStationError> {
        self.send_control_bytes(
            prefix,
            SITED_STATION_CONTROL_ACK_TITLE,
            &acknowledgement.to_bytes()?,
            patience,
        )
        .await
    }

    pub async fn management_snapshot(
        &self,
    ) -> Result<postilion::management::ManagementSnapshot, SitedStationError> {
        self.authorize_now()?;
        let station = self.station.lock().await;
        Ok(station
            .as_ref()
            .ok_or(SitedStationError::Stopped)?
            .management_snapshot())
    }

    pub async fn next_event(&self) -> Result<Event, SitedStationError> {
        let (now_ms, expires_at_ms) = self.authorize_now()?;
        let window = remaining_window(now_ms, expires_at_ms);
        let result = {
            let mut station = self.station.lock().await;
            let station = station.as_mut().ok_or(SitedStationError::Stopped)?;
            tokio::time::timeout(window, station.next_event()).await
        };
        match result {
            Ok(Some(event)) => Ok(event),
            Ok(None) => Err(SitedStationError::Stopped),
            Err(_) => self.stop_after_deadline().await,
        }
    }

    pub async fn stop(&self) {
        self.lease.close();
        self.watchdog.abort();
        self.station.lock().await.take();
    }

    pub async fn revoke(&self) -> Result<RemoteAuthRevocationOutcome, SitedStationError> {
        let outcome = self.lease.revoke()?;
        self.watchdog.abort();
        self.station.lock().await.take();
        Ok(outcome)
    }

    fn authorize_now(&self) -> Result<(u64, u64), SitedStationError> {
        let checked_at_ms = unix_time_ms()?;
        self.lease.authorize_at(checked_at_ms)?;
        let usable_at_ms = unix_time_ms()?;
        let expires_at_ms = self.lease.accepted_expiry_at(usable_at_ms)?;
        Ok((usable_at_ms, expires_at_ms))
    }

    async fn stop_after_deadline<T>(&self) -> Result<T, SitedStationError> {
        let now_ms = unix_time_ms()?;
        match self.lease.authorize_at(now_ms) {
            Ok(_) => Err(SitedStationError::OperationInterrupted),
            Err(error) => {
                self.station.lock().await.take();
                Err(error.into())
            },
        }
    }

    async fn send_control_bytes(
        &self,
        prefix: &str,
        title: &[u8],
        body: &[u8],
        patience: Duration,
    ) -> Result<Sent, SitedStationError> {
        let (now_ms, expires_at_ms) = self.authorize_now()?;
        let window = remaining_window(now_ms, expires_at_ms);
        let result = {
            let station = self.station.lock().await;
            let station = station.as_ref().ok_or(SitedStationError::Stopped)?;
            tokio::time::timeout(window, station.send_bytes(prefix, title, body, patience)).await
        };
        match result {
            Ok(result) => result.map_err(SitedStationError::Station),
            Err(_) => self.stop_after_deadline().await,
        }
    }
}

impl Drop for SitedStation {
    fn drop(&mut self) {
        self.watchdog.abort();
    }
}

#[derive(Debug)]
pub enum SitedStationError {
    Clock(std::time::SystemTimeError),
    Lease(SitedStationLeaseError),
    Control(SitedStationControlError),
    Station(postilion::Error),
    Stopped,
    OperationInterrupted,
}

impl From<std::time::SystemTimeError> for SitedStationError {
    fn from(error: std::time::SystemTimeError) -> Self {
        Self::Clock(error)
    }
}

impl From<SitedStationLeaseError> for SitedStationError {
    fn from(error: SitedStationLeaseError) -> Self {
        Self::Lease(error)
    }
}

impl From<SitedStationControlError> for SitedStationError {
    fn from(error: SitedStationControlError) -> Self {
        Self::Control(error)
    }
}

impl fmt::Display for SitedStationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Clock(error) => write!(f, "could not read the station clock: {error}"),
            Self::Lease(error) => write!(f, "station lease denied the operation: {error}"),
            Self::Control(error) => write!(f, "station control frame failed: {error}"),
            Self::Station(error) => write!(f, "Retinue station operation failed: {error}"),
            Self::Stopped => f.write_str("sited station is stopped"),
            Self::OperationInterrupted => f.write_str(
                "station operation was interrupted at its old deadline after a grant renewal; retry it",
            ),
        }
    }
}

impl std::error::Error for SitedStationError {}

fn unix_time_ms() -> Result<u64, std::time::SystemTimeError> {
    let duration = SystemTime::now().duration_since(UNIX_EPOCH)?;
    Ok(u64::try_from(duration.as_millis()).expect("unix millisecond count fits u64"))
}

fn remaining_window(now_ms: u64, expires_at_ms: u64) -> Duration {
    Duration::from_millis(expires_at_ms.saturating_sub(now_ms))
}

async fn watch_station_lease(lease: SitedStationLease, station: Arc<Mutex<Option<Station>>>) {
    loop {
        let now_ms = match unix_time_ms() {
            Ok(now_ms) => now_ms,
            Err(_) => {
                lease.close();
                station.lock().await.take();
                return;
            },
        };
        let expires_at_ms = lease.expires_at_ms();
        let window = remaining_window(now_ms, expires_at_ms);
        tokio::time::sleep(window).await;

        let now_ms = match unix_time_ms() {
            Ok(now_ms) => now_ms,
            Err(_) => {
                lease.close();
                station.lock().await.take();
                return;
            },
        };
        if lease.authorize_at(now_ms).is_err() {
            station.lock().await.take();
            return;
        }
    }
}

#[cfg(test)]
mod tests;
