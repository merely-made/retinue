use retinue::command::{
    COUNTER_WINDOW, Command, HEADER_LEN, MAX_COMMAND_LEN, MAX_PAYLOAD, Refusal, TargetClass,
    VERSION, Verifier,
};
use retinue::hash::{ADDRESS_HASH_LEN, AddressHash};
use retinue::identity::{IDENTITY_LEN, PrivateIdentity, SIGNATURE_LEN};

fn operator(fill: u8) -> PrivateIdentity {
    let mut secret = [0u8; IDENTITY_LEN];
    secret[..32].fill(fill);
    secret[32..].fill(fill ^ 0xff);
    PrivateIdentity::from_secret_bytes(&secret)
}

fn node() -> AddressHash {
    AddressHash::from_bytes([0x0a; ADDRESS_HASH_LEN])
}

fn verifier_for(op: &PrivateIdentity) -> Verifier<4> {
    let mut verifier = Verifier::new(node());
    verifier.authorize(*op.public()).unwrap();
    verifier
}

fn command<'a>(op: &PrivateIdentity, counter: u64, payload: &'a [u8]) -> Command<'a> {
    Command {
        key_id: op.hash(),
        class: TargetClass::Node,
        target: node(),
        counter,
        opcode: 7,
        payload,
    }
}

#[test]
fn a_signed_command_verifies_and_reports_what_it_said() {
    let op = operator(0x11);
    let mut verifier = verifier_for(&op);
    let wire = command(&op, 1, b"restart").sign(&op).unwrap();
    let accepted = verifier.accept(&wire).unwrap();
    assert_eq!(accepted.opcode, 7);
    assert_eq!(accepted.payload, b"restart");
    assert_eq!(accepted.key_id, op.hash());
    assert_eq!(verifier.accepted(), 1);
    assert_eq!(verifier.refusals(), 0);
}

#[test]
fn verified_command_is_an_authenticated_read_only_projection() {
    let op = operator(0x11);
    let mut verifier = verifier_for(&op);
    let wire = command(&op, 1, b"restart").sign(&op).unwrap();

    let verified = verifier.verify(&wire).unwrap();
    assert_eq!(verified.key_id(), op.hash());
    assert_eq!(verified.class(), TargetClass::Node);
    assert_eq!(verified.target(), node());
    assert_eq!(verified.counter(), 1);
    assert_eq!(verified.opcode(), 7);
    assert_eq!(verified.payload(), b"restart");
    assert_eq!(verified.as_command().payload, b"restart");
    assert_eq!(verifier.accepted(), 1);
    assert_eq!(verifier.refusals(), 0);
}

#[test]
fn a_refused_verification_leaves_the_counter_unchanged() {
    let op = operator(0x11);
    let mut verifier = verifier_for(&op);
    let mut wrong_target = command(&op, 1, b"restart");
    wrong_target.target = AddressHash::from_bytes([0xbb; ADDRESS_HASH_LEN]);

    assert!(matches!(
        verifier.verify(&wrong_target.sign(&op).unwrap()),
        Err(Refusal::WrongTarget)
    ));
    assert_eq!(verifier.accepted(), 0);
    assert_eq!(verifier.refusals(), 1);
    assert_eq!(verifier.ledger().next().unwrap().counter, 0);

    assert!(
        verifier
            .verify(&command(&op, 1, b"restart").sign(&op).unwrap())
            .is_ok()
    );
    assert_eq!(verifier.accepted(), 1);
    assert_eq!(verifier.refusals(), 1);
    assert_eq!(verifier.ledger().next().unwrap().counter, 1);
}

#[test]
fn command_debug_redacts_payload_but_reports_metadata() {
    let op = operator(0x11);
    let secret = b"SUPER_SECRET_WIFI_PASSWORD_7f2c";
    let rendered = format!("{:?}", command(&op, 1, secret));

    assert!(!rendered.contains("SUPER_SECRET_WIFI_PASSWORD_7f2c"));
    assert!(rendered.contains("opcode"));
    assert!(rendered.contains("payload_len"));
    assert!(rendered.contains(&secret.len().to_string()));
}

#[test]
fn verified_command_debug_redacts_payload_but_reports_metadata() {
    let op = operator(0x11);
    let secret = b"SUPER_SECRET_WIFI_PASSWORD_7f2c";
    let mut verifier = verifier_for(&op);
    let wire = command(&op, 1, secret).sign(&op).unwrap();
    let verified = verifier.verify(&wire).unwrap();
    let rendered = format!("{verified:?}");

    assert!(!rendered.contains("SUPER_SECRET_WIFI_PASSWORD_7f2c"));
    assert!(rendered.contains("VerifiedCommand"));
    assert!(rendered.contains("opcode"));
    assert!(rendered.contains("payload_len"));
    assert!(rendered.contains(&secret.len().to_string()));
}

#[test]
fn the_same_bytes_verify_no_matter_which_bearer_carried_them() {
    let op = operator(0x11);
    let wire = command(&op, 1, b"ping").sign(&op).unwrap();
    let mut serial = verifier_for(&op);
    let mut over_the_air = verifier_for(&op);
    assert_eq!(
        serial.accept(&wire).unwrap(),
        over_the_air.accept(&wire).unwrap()
    );
}

#[test]
fn a_replayed_command_is_refused() {
    let op = operator(0x11);
    let mut verifier = verifier_for(&op);
    let wire = command(&op, 5, b"once").sign(&op).unwrap();
    assert!(verifier.accept(&wire).is_ok());
    assert_eq!(verifier.accept(&wire), Err(Refusal::CounterReplayed));
    let earlier = command(&op, 4, b"earlier").sign(&op).unwrap();
    assert_eq!(verifier.accept(&earlier), Err(Refusal::CounterReplayed));
    assert_eq!(verifier.refusals(), 2);
}

#[test]
fn a_replayed_command_is_still_refused_after_a_reboot_that_restored_the_ledger() {
    let op = operator(0x11);
    let mut verifier = verifier_for(&op);
    let wire = command(&op, 9, b"once").sign(&op).unwrap();
    assert!(verifier.accept(&wire).is_ok());

    let saved: Vec<(AddressHash, u64)> = verifier
        .ledger()
        .map(|op| (op.key_id, op.counter))
        .collect();

    let mut rebooted = verifier_for(&op);
    for (key_id, counter) in saved {
        assert!(rebooted.restore(key_id, counter));
    }
    assert_eq!(rebooted.accept(&wire), Err(Refusal::CounterReplayed));
}

#[test]
fn a_restore_can_never_walk_a_counter_backwards() {
    let op = operator(0x11);
    let mut verifier = verifier_for(&op);
    assert!(
        verifier
            .accept(&command(&op, 100, b"").sign(&op).unwrap())
            .is_ok()
    );
    assert!(verifier.restore(op.hash(), 3));
    assert_eq!(verifier.ledger().next().unwrap().counter, 100);
}

#[test]
fn a_counter_far_beyond_the_window_is_refused_so_one_capture_cannot_lock_an_operator_out() {
    let op = operator(0x11);
    let mut verifier = verifier_for(&op);
    let far = command(&op, u64::MAX, b"lockout").sign(&op).unwrap();
    assert_eq!(verifier.accept(&far), Err(Refusal::CounterTooFar));
    assert!(
        verifier
            .accept(&command(&op, 1, b"fine").sign(&op).unwrap())
            .is_ok()
    );
    let edge = command(&op, 1 + COUNTER_WINDOW, b"edge").sign(&op).unwrap();
    assert!(verifier.accept(&edge).is_ok());
}

#[test]
fn an_unallowlisted_operator_authorizes_nothing() {
    let known = operator(0x11);
    let stranger = operator(0x22);
    let mut verifier = verifier_for(&known);
    let wire = command(&stranger, 1, b"open").sign(&stranger).unwrap();
    assert_eq!(verifier.accept(&wire), Err(Refusal::UnknownKey));
}

#[test]
fn revoking_a_key_stops_its_commands() {
    let op = operator(0x11);
    let mut verifier = verifier_for(&op);
    assert!(
        verifier
            .accept(&command(&op, 1, b"").sign(&op).unwrap())
            .is_ok()
    );
    assert!(verifier.revoke(op.hash()));
    assert_eq!(
        verifier.accept(&command(&op, 2, b"").sign(&op).unwrap()),
        Err(Refusal::UnknownKey)
    );
    assert!(!verifier.revoke(op.hash()));
}

#[test]
fn re_authorizing_a_known_key_does_not_reopen_its_replay_window() {
    let op = operator(0x11);
    let mut verifier = verifier_for(&op);
    let wire = command(&op, 5, b"once").sign(&op).unwrap();
    assert!(verifier.accept(&wire).is_ok());
    verifier.authorize(*op.public()).unwrap();
    assert_eq!(verifier.accept(&wire), Err(Refusal::CounterReplayed));
}

#[test]
fn a_command_for_another_node_is_refused() {
    let op = operator(0x11);
    let mut verifier = verifier_for(&op);
    let mut elsewhere = command(&op, 1, b"");
    elsewhere.target = AddressHash::from_bytes([0xbb; ADDRESS_HASH_LEN]);
    assert_eq!(
        verifier.accept(&elsewhere.sign(&op).unwrap()),
        Err(Refusal::WrongTarget)
    );
}

#[test]
fn a_fleet_command_reaches_only_nodes_in_that_fleet() {
    let op = operator(0x11);
    let fleet = AddressHash::from_bytes([0xf1; ADDRESS_HASH_LEN]);
    let mut wire = command(&op, 1, b"all-stop");
    wire.class = TargetClass::Fleet;
    wire.target = fleet;
    let signed = wire.sign(&op).unwrap();

    let mut outsider = verifier_for(&op);
    assert_eq!(outsider.accept(&signed), Err(Refusal::WrongTarget));

    let mut member = verifier_for(&op);
    member.join_fleet(fleet);
    assert!(member.accept(&signed).is_ok());

    let mut other_fleet = verifier_for(&op);
    other_fleet.join_fleet(AddressHash::from_bytes([0xf2; ADDRESS_HASH_LEN]));
    assert_eq!(other_fleet.accept(&signed), Err(Refusal::WrongTarget));
}

#[test]
fn a_forged_or_tampered_command_is_refused() {
    let op = operator(0x11);
    let mut verifier = verifier_for(&op);
    let good = command(&op, 1, b"safe").sign(&op).unwrap();

    for at in [0, 1, 34, 42, 43, HEADER_LEN, HEADER_LEN + 3] {
        let mut forged = good.clone();
        forged[at] ^= 0x01;
        assert!(
            verifier.accept(&forged).is_err(),
            "a flipped byte at {at} was accepted"
        );
    }
    let mut forged = good.clone();
    let last = forged.len() - 1;
    forged[last] ^= 0x01;
    assert_eq!(verifier.accept(&forged), Err(Refusal::BadSignature));
    assert!(verifier.accept(&good).is_ok());
}

#[test]
fn a_command_signed_for_a_different_domain_does_not_verify() {
    let op = operator(0x11);
    let mut verifier = verifier_for(&op);
    let wire = command(&op, 1, b"x").sign(&op).unwrap();
    let envelope_len = wire.len() - SIGNATURE_LEN;
    let mut naked = wire[..envelope_len].to_vec();
    naked.extend_from_slice(&op.sign(&wire[..envelope_len]));
    assert_eq!(verifier.accept(&naked), Err(Refusal::BadSignature));
}

#[test]
fn malformed_input_is_refused_without_panicking() {
    let op = operator(0x11);
    let mut verifier = verifier_for(&op);
    let good = command(&op, 1, b"payload").sign(&op).unwrap();

    assert_eq!(verifier.accept(&[]), Err(Refusal::Malformed));
    for cut in 0..good.len() {
        assert!(verifier.accept(&good[..cut]).is_err());
    }
    let mut extended = good.to_vec();
    extended.push(0);
    assert_eq!(verifier.accept(&extended), Err(Refusal::Malformed));

    let mut wrong_version = good.clone();
    wrong_version[0] = VERSION + 1;
    assert_eq!(
        verifier.accept(&wrong_version),
        Err(Refusal::UnknownVersion)
    );

    let mut wrong_class = good.clone();
    wrong_class[1] = 9;
    assert_eq!(verifier.accept(&wrong_class), Err(Refusal::Malformed));

    let mut lying_length = good.clone();
    lying_length[43] = 0xff;
    lying_length[44] = 0xff;
    assert_eq!(verifier.accept(&lying_length), Err(Refusal::PayloadTooLong));
}

#[test]
fn an_oversized_payload_is_refused_at_signing_time() {
    let op = operator(0x11);
    let payload = [0u8; MAX_PAYLOAD + 1];
    assert_eq!(
        command(&op, 1, &payload).sign(&op),
        Err(Refusal::PayloadTooLong)
    );
    let payload = [0u8; MAX_PAYLOAD];
    let mut verifier = verifier_for(&op);
    let wire = command(&op, 1, &payload).sign(&op).unwrap();
    assert_eq!(wire.len(), MAX_COMMAND_LEN);
    assert!(verifier.accept(&wire).is_ok());
}

#[test]
fn the_allowlist_is_bounded_and_says_so() {
    let mut verifier: Verifier<2> = Verifier::new(node());
    assert!(verifier.authorize(*operator(0x11).public()).is_ok());
    assert!(verifier.authorize(*operator(0x22).public()).is_ok());
    assert_eq!(
        verifier.authorize(*operator(0x33).public()),
        Err(Refusal::AllowlistFull)
    );
}

#[test]
fn the_key_id_on_the_wire_is_always_the_signer() {
    let op = operator(0x11);
    let mut lying = command(&op, 1, b"");
    lying.key_id = AddressHash::from_bytes([0x99; ADDRESS_HASH_LEN]);
    let wire = lying.sign(&op).unwrap();
    let mut verifier = verifier_for(&op);
    assert_eq!(verifier.accept(&wire).unwrap().key_id, op.hash());
}
