use std::collections::VecDeque;

use personae::carry::DeviceId;
use personae::InMemoryProvider;

use crate::authority::test_support::TestWallet;
use postilion::control::first_owner::v4_usb_claim_plan;
use radio_hand::control::{
    ClaimResponse, FirstOwnerRequest, FirstOwnerResponse, FirstWriteStatus, NodeId,
    PairEvidence, ResumeResponse,
};
use radio_hand::region::Region;
use tempfile::tempdir;

use super::*;

struct FirstOwnerScript {
    replies: VecDeque<Result<FirstOwnerResponse, &'static str>>,
    requests: Vec<FirstOwnerRequest>,
}

impl FirstOwnerScript {
    fn new(
        replies: impl IntoIterator<Item = Result<FirstOwnerResponse, &'static str>>,
    ) -> Self {
        Self {
            replies: replies.into_iter().collect(),
            requests: Vec::new(),
        }
    }
}

impl FirstOwnerExchange for FirstOwnerScript {
    type Error = &'static str;

    fn exchange(
        &mut self,
        request: FirstOwnerRequest,
    ) -> impl std::future::Future<Output = Result<FirstOwnerResponse, Self::Error>> {
        self.requests.push(request);
        std::future::ready(self.replies.pop_front().expect("script reply"))
    }
}

#[test]
fn controller_claims_through_a_carrier_without_exposing_or_reusing_station_identity() {
    let provider: Arc<dyn IdentityProvider> = Arc::new(InMemoryProvider::from_seed([0x44; 32]));
    let scope = b"first-owner-controller:west-wall";
    let credential = FirstOwnerCredential::derive(&provider, scope).unwrap();
    let station =
        SitedStationCredential::derive_for_device(provider.clone(), DeviceId::new()).unwrap();
    let mut phy = postilion::profile(250_000);
    phy.frequency_hz = 906_875_000;
    phy.tx_power_dbm = 17;
    let plan = v4_usb_claim_plan(Region::Us915, phy).unwrap();
    let mut controller = FirstOwnerController::new(FirstOwnerScript::new([
        Ok(FirstOwnerResponse::Inspect {
            status: FirstWriteStatus {
                control: PairEvidence::Blank,
                pending: PairEvidence::Blank,
            },
            node: NodeId([0x22; 16]),
            nonce: [0x51; 32],
        }),
        Ok(FirstOwnerResponse::Claim(ClaimResponse::Staged)),
        Ok(FirstOwnerResponse::Resume(ResumeResponse::Committed)),
    ]));

    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()
        .unwrap();
    assert!(matches!(
        runtime.block_on(claim_first_owner(&provider, scope, &mut controller, plan)),
        Ok(ClaimOutcome::Committed)
    ));

    let script = controller.into_carrier();
    assert!(matches!(script.requests[0], FirstOwnerRequest::Inspect));
    let FirstOwnerRequest::Claim(claim) = &script.requests[1] else {
        panic!("the credential must claim after a fresh inspection");
    };
    assert_eq!(
        claim.claim().owner_public_identity(),
        &credential.identity.public().to_public_bytes()
    );
    assert_ne!(
        claim.claim().owner_public_identity(),
        &station.public_identity().to_public_bytes()
    );
    assert!(matches!(script.requests[2], FirstOwnerRequest::Resume));
}

#[test]
fn one_persona_and_station_scope_keep_the_same_reticulum_address() {
    let provider: Arc<dyn IdentityProvider> = Arc::new(InMemoryProvider::from_seed([0x44; 32]));
    let device_id = DeviceId::new();
    let first = SitedStationCredential::derive_for_device(provider.clone(), device_id).unwrap();
    let second = SitedStationCredential::derive_for_device(provider.clone(), device_id).unwrap();

    assert_eq!(
        first.public_identity().hash(),
        second.public_identity().hash()
    );
}

#[test]
fn station_scopes_cannot_share_a_reticulum_address_accidentally() {
    let provider: Arc<dyn IdentityProvider> = Arc::new(InMemoryProvider::from_seed([0x44; 32]));
    let first = SitedStationCredential::derive_for_device(provider.clone(), DeviceId::new()).unwrap();
    let second = SitedStationCredential::derive_for_device(provider.clone(), DeviceId::new()).unwrap();

    assert_ne!(
        first.public_identity().hash(),
        second.public_identity().hash()
    );
}

#[test]
fn credential_provisions_a_sealed_head_without_exporting_its_identity() {
    let storage_root = tempdir().unwrap();
    let storage = SealedRecordStorage::open_with_key(storage_root.path(), [0x43; 32]);
    let provider: Arc<dyn IdentityProvider> = Arc::new(InMemoryProvider::from_seed([0x44; 32]));
    let device_id = DeviceId::new();
    let credential = SitedStationCredential::derive_for_device(provider.clone(), device_id).unwrap();

    let head = credential
        .provision_head(storage.clone(), "station/ridge-north.json")
        .unwrap();
    let restored = SitedStationHead::restore(storage, "station/ridge-north.json").unwrap();

    assert_eq!(head.device_id(), device_id);
    assert_eq!(restored.device_id(), device_id);
    assert_eq!(restored.public_identity(), credential.public_identity());
}

#[test]
fn station_config_is_a_typed_injection_not_an_identity_path() {
    let provider: Arc<dyn IdentityProvider> = Arc::new(InMemoryProvider::from_seed([0x44; 32]));
    let credential =
        SitedStationCredential::derive_for_device(provider.clone(), DeviceId::new()).unwrap();
    let config = credential.station_config("COM7", "Ridge north");

    assert_eq!(config.port, "COM7");
    assert_eq!(config.name, "Ridge north");
    assert_eq!(
        config.identity.public().hash(),
        credential.public_identity().hash()
    );
}

#[test]
fn station_lease_is_egress_only_renews_before_expiry_and_then_fails_closed() {
    let root = tempdir().unwrap();
    let wallet = TestWallet::new(root.path(), 0x5a);
    let provider: Arc<dyn IdentityProvider> = Arc::new(wallet.provider());
    let device_id = DeviceId::new();
    let credential = SitedStationCredential::derive_for_device(provider.clone(), device_id).unwrap();

    let grant = credential
        .issue_remote_auth_grant(wallet.as_ref(), device_id, "Ridge north", 100, 200)
        .unwrap();
    let set = grant.signed();
    assert!(
        set.personas.is_empty(),
        "a station gets no persona authority"
    );
    let certificate = set.device.as_ref().expect("a device certificate");
    assert_eq!(
        certificate
            .certificate
            .scope
            .actions
            .iter()
            .collect::<Vec<_>>(),
        ["transport.egress"]
    );
    assert_eq!(certificate.certificate.remaining_delegation_depth, 0);

    let lease = credential
        .acquire_lease(root.path(), device_id, 199, wallet.clone())
        .unwrap();
    assert_eq!(lease.expires_at_ms(), 200);
    credential
        .issue_remote_auth_grant(wallet.as_ref(), device_id, "Ridge north", 199, 300)
        .unwrap();
    assert_eq!(lease.authorize_at(199).unwrap(), 300);
    assert_eq!(lease.authorize_at(200).unwrap(), 300);

    let expiry = lease.authorize_at(300).unwrap_err();
    assert!(matches!(
        expiry,
        SitedStationLeaseError::DeadlineElapsed {
            expires_at_ms: 300,
            ..
        }
    ));
    assert!(lease.is_closed());

    credential
        .issue_remote_auth_grant(wallet.as_ref(), device_id, "Ridge north", 300, 400)
        .unwrap();
    let closed = lease.authorize_at(301).unwrap_err();
    assert!(matches!(closed, SitedStationLeaseError::Closed { .. }));
}

#[test]
fn station_lease_fails_closed_when_the_host_revokes_the_device() {
    let root = tempdir().unwrap();
    let wallet = TestWallet::new(root.path(), 0x5a);
    let provider: Arc<dyn IdentityProvider> = Arc::new(wallet.provider());
    let device_id = DeviceId::new();
    let credential = SitedStationCredential::derive_for_device(provider.clone(), device_id).unwrap();
    credential
        .issue_remote_auth_grant(wallet.as_ref(), device_id, "Ridge north", 100, 200)
        .unwrap();
    let lease = credential
        .acquire_lease(root.path(), device_id, 199, wallet.clone())
        .unwrap();

    let outcome = lease.revoke().unwrap();
    assert_eq!(outcome.device_id, device_id);
    let revoked = lease.authorize_at(199).unwrap_err();
    assert!(matches!(revoked, SitedStationLeaseError::Closed { .. }));
    assert!(lease.is_closed());
}

#[test]
fn a_replacement_written_after_the_last_accepted_deadline_cannot_revive_a_lease() {
    let root = tempdir().unwrap();
    let wallet = TestWallet::new(root.path(), 0x5a);
    let provider: Arc<dyn IdentityProvider> = Arc::new(wallet.provider());
    let device_id = DeviceId::new();
    let credential = SitedStationCredential::derive_for_device(provider.clone(), device_id).unwrap();
    credential
        .issue_remote_auth_grant(wallet.as_ref(), device_id, "Ridge north", 100, 200)
        .unwrap();
    let lease = credential
        .acquire_lease(root.path(), device_id, 199, wallet.clone())
        .unwrap();

    credential
        .issue_remote_auth_grant(wallet.as_ref(), device_id, "Ridge north", 200, 300)
        .unwrap();
    let expired = lease.authorize_at(200).unwrap_err();

    assert!(matches!(
        expired,
        SitedStationLeaseError::DeadlineElapsed {
            expires_at_ms: 200,
            ..
        }
    ));
    assert!(lease.is_closed());
}

#[test]
fn commissioning_refuses_a_credential_from_another_persona() {
    let root = tempdir().unwrap();
    let wallet = TestWallet::new(root.path(), 0x5a);
    let foreign_provider: Arc<dyn IdentityProvider> = Arc::new(InMemoryProvider::from_seed([0x77; 32]));
    let credential =
        SitedStationCredential::derive_for_device(foreign_provider.clone(), DeviceId::new()).unwrap();

    let error = credential
        .issue_remote_auth_grant(wallet.as_ref(), DeviceId::new(), "Ridge north", 100, 200)
        .unwrap_err();
    assert!(matches!(error, SitedStationGrantError::IssuerMismatch));
}
