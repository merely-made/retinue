use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use sporran::station_grant::{SitedStationGrant, SitedStationGrantError};
use personae::carry::{DeviceId, RemoteAuthRevocationOutcome};

use crate::authority::StationAuthority;

#[derive(Clone)]
pub struct SitedStationLease {
    data_root: PathBuf,
    device_id: DeviceId,
    station_ed25519_public_key: [u8; 32],
    state: Arc<Mutex<LeaseState>>,
    authority: Arc<dyn StationAuthority>,
}

impl fmt::Debug for SitedStationLease {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SitedStationLease")
            .field("data_root", &self.data_root)
            .field("device_id", &self.device_id)
            .field("state", &self.state)
            .finish_non_exhaustive()
    }
}

#[derive(Debug)]
struct LeaseState {
    closed: bool,
    expires_at_ms: u64,
}

impl SitedStationLease {
    pub fn acquire(
        data_root: impl AsRef<Path>,
        device_id: DeviceId,
        station_ed25519_public_key: [u8; 32],
        now_ms: u64,
        authority: Arc<dyn StationAuthority>,
    ) -> Result<Self, SitedStationLeaseError> {
        let data_root = data_root.as_ref().to_path_buf();
        let grant = SitedStationGrant::load_active(
            &data_root,
            device_id,
            station_ed25519_public_key,
            now_ms,
        )?;
        Ok(Self {
            data_root,
            device_id,
            station_ed25519_public_key,
            state: Arc::new(Mutex::new(LeaseState {
                closed: false,
                expires_at_ms: grant.expires_at_ms(),
            })),
            authority,
        })
    }

    pub fn authorize_at(&self, now_ms: u64) -> Result<u64, SitedStationLeaseError> {
        let current_expiry = self.accepted_expiry_at(now_ms)?;

        match SitedStationGrant::load_active(
            &self.data_root,
            self.device_id,
            self.station_ed25519_public_key,
            now_ms,
        ) {
            Ok(grant) => {
                let mut state = self.state.lock().expect("station lease mutex poisoned");
                if state.closed {
                    return Err(SitedStationLeaseError::Closed {
                        device_id: self.device_id,
                    });
                }
                if now_ms >= current_expiry {
                    state.closed = true;
                    return Err(SitedStationLeaseError::DeadlineElapsed {
                        device_id: self.device_id,
                        expires_at_ms: current_expiry,
                        now_ms,
                    });
                }
                state.expires_at_ms = grant.expires_at_ms();
                Ok(state.expires_at_ms)
            },
            Err(error) => {
                self.close();
                Err(error.into())
            },
        }
    }

    pub(crate) fn accepted_expiry_at(&self, now_ms: u64) -> Result<u64, SitedStationLeaseError> {
        let mut state = self.state.lock().expect("station lease mutex poisoned");
        if state.closed {
            return Err(SitedStationLeaseError::Closed {
                device_id: self.device_id,
            });
        }
        if now_ms >= state.expires_at_ms {
            state.closed = true;
            return Err(SitedStationLeaseError::DeadlineElapsed {
                device_id: self.device_id,
                expires_at_ms: state.expires_at_ms,
                now_ms,
            });
        }
        Ok(state.expires_at_ms)
    }

    pub fn close(&self) {
        self.state
            .lock()
            .expect("station lease mutex poisoned")
            .closed = true;
    }

    pub fn revoke(&self) -> Result<RemoteAuthRevocationOutcome, SitedStationLeaseError> {
        let outcome = self
            .authority
            .revoke_device(self.device_id)
            .map_err(SitedStationLeaseError::Storage)?;
        self.close();
        Ok(outcome)
    }

    pub fn is_closed(&self) -> bool {
        self.state
            .lock()
            .expect("station lease mutex poisoned")
            .closed
    }

    pub fn expires_at_ms(&self) -> u64 {
        self.state
            .lock()
            .expect("station lease mutex poisoned")
            .expires_at_ms
    }

    pub fn device_id(&self) -> DeviceId {
        self.device_id
    }
}

#[derive(Debug)]
pub enum SitedStationLeaseError {
    Storage(std::io::Error),
    Grant(SitedStationGrantError),
    Closed {
        device_id: DeviceId,
    },
    DeadlineElapsed {
        device_id: DeviceId,
        expires_at_ms: u64,
        now_ms: u64,
    },
}

impl From<SitedStationGrantError> for SitedStationLeaseError {
    fn from(error: SitedStationGrantError) -> Self {
        Self::Grant(error)
    }
}

impl fmt::Display for SitedStationLeaseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Storage(error) => write!(f, "sited station lease storage failed: {error}"),
            Self::Grant(error) => write!(f, "sited station lease refused: {error}"),
            Self::Closed { device_id } => write!(
                f,
                "sited station lease for {} is closed; reopen under a new active grant",
                device_id.as_uuid()
            ),
            Self::DeadlineElapsed {
                device_id,
                expires_at_ms,
                now_ms,
            } => write!(
                f,
                "sited station lease for {} expired at {expires_at_ms}; checked at {now_ms}",
                device_id.as_uuid()
            ),
        }
    }
}

impl std::error::Error for SitedStationLeaseError {}
