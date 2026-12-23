use crate::authority::test_support::TestWallet;
use tempfile::tempdir;

use super::*;
use crate::{SITED_STATION_CONTROL_TITLE, SitedStationCredential};

#[test]
fn accepted_control_is_sealed_before_its_ack_and_survives_restart() {
    let wallet = tempdir().unwrap();
    let storage_root = tempdir().unwrap();
    let custodian = TestWallet::new(wallet.path(), 0x5a);
    let provider: std::sync::Arc<dyn personae::IdentityProvider> = std::sync::Arc::new(custodian.provider());
    let device_id = DeviceId::new();
    let credential = SitedStationCredential::derive_for_device(provider.clone(), device_id).unwrap();
    let grant = credential
        .issue_remote_auth_grant(custodian.as_ref(), device_id, "Ridge north", 100, 200)
        .unwrap();
    let storage = SealedRecordStorage::open_with_key(storage_root.path(), [0x55; 32]);
    let head = SitedStationHead::provision(
        storage.clone(),
        "station/ridge-north.json",
        device_id,
        credential.identity.clone(),
    )
    .unwrap();

    let control = credential.control_signer().grant(&grant).unwrap();
    let acknowledgement = head
        .receive_delivery(
            SITED_STATION_CONTROL_TITLE,
            &control.to_bytes().unwrap(),
            101,
        )
        .unwrap()
        .expect("control title should produce an acknowledgement");
    assert_eq!(
        acknowledgement
            .verify(credential.public_identity(), &control)
            .unwrap(),
        &crate::SitedStationControlResult::GrantInstalled { expires_at_ms: 200 }
    );

    let restored = SitedStationHead::restore(storage, "station/ridge-north.json").unwrap();
    assert_eq!(restored.public_identity(), credential.public_identity());
    assert_eq!(restored.authorize_at(199).unwrap(), 200);
}

#[test]
fn expiry_is_persisted_so_restart_cannot_restore_authority() {
    let wallet = tempdir().unwrap();
    let storage_root = tempdir().unwrap();
    let custodian = TestWallet::new(wallet.path(), 0x5a);
    let provider: std::sync::Arc<dyn personae::IdentityProvider> = std::sync::Arc::new(custodian.provider());
    let device_id = DeviceId::new();
    let credential = SitedStationCredential::derive_for_device(provider.clone(), device_id).unwrap();
    let grant = credential
        .issue_remote_auth_grant(custodian.as_ref(), device_id, "Ridge north", 100, 200)
        .unwrap();
    let storage = SealedRecordStorage::open_with_key(storage_root.path(), [0x56; 32]);
    let head = SitedStationHead::provision(
        storage.clone(),
        "station/ridge-north.json",
        device_id,
        credential.identity.clone(),
    )
    .unwrap();
    let control = credential.control_signer().grant(&grant).unwrap();
    head.receive_delivery(
        SITED_STATION_CONTROL_TITLE,
        &control.to_bytes().unwrap(),
        101,
    )
    .unwrap();

    assert!(head.authorize_at(200).is_err());
    let restored = SitedStationHead::restore(storage, "station/ridge-north.json").unwrap();
    assert!(restored.is_closed());
    assert!(restored.authorize_at(201).is_err());
}

#[test]
fn revoke_is_persisted_before_its_ack_so_restart_cannot_restore_authority() {
    let wallet = tempdir().unwrap();
    let storage_root = tempdir().unwrap();
    let custodian = TestWallet::new(wallet.path(), 0x5a);
    let provider: std::sync::Arc<dyn personae::IdentityProvider> = std::sync::Arc::new(custodian.provider());
    let device_id = DeviceId::new();
    let credential = SitedStationCredential::derive_for_device(provider.clone(), device_id).unwrap();
    let grant = credential
        .issue_remote_auth_grant(custodian.as_ref(), device_id, "Ridge north", 100, 200)
        .unwrap();
    let storage = SealedRecordStorage::open_with_key(storage_root.path(), [0x58; 32]);
    let head = SitedStationHead::provision(
        storage.clone(),
        "station/ridge-north.json",
        device_id,
        credential.identity.clone(),
    )
    .unwrap();
    let grant_control = credential.control_signer().grant(&grant).unwrap();
    head.receive_delivery(
        SITED_STATION_CONTROL_TITLE,
        &grant_control.to_bytes().unwrap(),
        101,
    )
    .unwrap();

    let revoke = credential.control_signer().revoke(150).unwrap();
    let acknowledgement = head
        .receive_delivery(
            SITED_STATION_CONTROL_TITLE,
            &revoke.to_bytes().unwrap(),
            150,
        )
        .unwrap()
        .expect("revoke should produce an acknowledgement");
    assert_eq!(
        acknowledgement
            .verify(credential.public_identity(), &revoke)
            .unwrap(),
        &crate::SitedStationControlResult::Revoked
    );

    let restored = SitedStationHead::restore(storage, "station/ridge-north.json").unwrap();
    assert!(restored.is_closed());
    assert!(restored.authorize_at(151).is_err());
}

#[test]
fn sealed_record_requires_its_storage_key() {
    let storage_root = tempdir().unwrap();
    let storage = SealedRecordStorage::open_with_key(storage_root.path(), [0x57; 32]);
    let device_id = DeviceId::new();
    let identity = PrivateIdentity::from_secret_bytes(&[0x7c; 64]);
    SitedStationHead::provision(storage, "station/ridge-north.json", device_id, identity)
        .unwrap();

    let text =
        std::fs::read_to_string(storage_root.path().join("station/ridge-north.json")).unwrap();
    assert!(!text.contains("station_secret"));

    let wrong_key = SealedRecordStorage::open_with_key(storage_root.path(), [0x58; 32]);
    assert!(matches!(
        SitedStationHead::restore(wrong_key, "station/ridge-north.json"),
        Err(SitedStationHeadError::Storage(_))
    ));
}
