// Copyright 2026 Mark Alan Boykin
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.
// SPDX-License-Identifier: MPL-2.0

use std::collections::BTreeMap;

use chirograph::{
    AdvertisedAction, Carrier, CarrierRequestBody, CarrierResponseBody, IntentInvocation,
    IntentResult, PortableCardV1, ProjectionRequest, ProjectionSession, ProjectionSnapshot,
    ProtocolVersion, ResourceRequest, ResumeReply, ResumeRequest, Revision, SceneEpoch,
};
use graphshell_endpoint::local::LocalCarrier;
use graphshell_endpoint::{
    IntentSink, PresentationSource, ProjectionCatalog, ProjectionNoticeSource, ProjectionSource,
    ResumableProjectionSource,
};
use sceno::InstanceId;

use super::*;

const READINGS: usize = 0;
const BOARDS: usize = 1;
const REQUESTS: usize = 2;

fn cadence(secs: u32) -> Cadence {
    Cadence::from_secs(secs).unwrap()
}

fn board(name: &str) -> BoardId {
    BoardId(name.into())
}

/// A station with two boards, both recorded every five minutes.
fn station() -> StationRoute {
    let station = StationRoute::new(StationConfig::new("home")).unwrap();
    assert!(station.add_board(board("v4-a"), "Heltec V4 A", cadence(300)));
    assert!(station.add_board(board("t114"), "T114", cadence(300)));
    station
}

fn reading(name: &str, boot: u64, sequence: u64) -> Reading {
    Reading {
        board: board(name),
        boot,
        sequence,
        uptime_ms: sequence * 1000,
        measures: vec![
            Measure::new("Noise floor", -112.0, "dBm"),
            Measure::new("Channel load", 3.25, "%"),
        ],
    }
}

fn request(viewer: &Viewer, projection: usize) -> ProjectionRequest {
    viewer.describe().projections[projection].request.clone()
}

fn read(viewer: &mut Viewer, projection: usize) -> ProjectionSnapshot {
    let request = request(viewer, projection);
    viewer.snapshot(request).unwrap()
}

fn cards(viewer: &mut Viewer, projection: usize) -> Vec<PortableCardV1> {
    let snapshot = read(viewer, projection);
    snapshot
        .presentation
        .bindings
        .iter()
        .map(|binding| {
            let offer = &snapshot.presentation.offers[&binding.key][0];
            let reply = viewer
                .resource(ResourceRequest {
                    session: snapshot.session.clone(),
                    resource: offer.resource,
                })
                .unwrap();
            serde_json::from_slice(&reply.bytes).unwrap()
        })
        .collect()
}

fn actions(snapshot: &ProjectionSnapshot) -> Vec<&AdvertisedAction> {
    snapshot
        .presentation
        .offers
        .values()
        .flatten()
        .flat_map(|offer| &offer.semantics.actions)
        .collect()
}

fn payload(schema: &str, fields: &[(&str, &str)]) -> Vec<u8> {
    let mut values = BTreeMap::from([("schema".to_string(), schema.to_string())]);
    values.extend(fields.iter().map(|(name, value)| (name.to_string(), value.to_string())));
    chirograph::wire::encode(&values).unwrap()
}

fn invocation(snapshot: &ProjectionSnapshot, target: u32, every: &str) -> IntentInvocation {
    IntentInvocation {
        session: snapshot.session.clone(),
        target: InstanceId(target),
        observed_epoch: snapshot.scene.epoch,
        observed_revision: snapshot.scene.revision,
        intent: CADENCE_INTENT.into(),
        payload: payload(CADENCE_SCHEMA, &[(CADENCE_FIELD, every)]),
    }
}

/// Reads the boards and asks for a cadence through the advertised form.
fn ask(viewer: &mut Viewer, target: u32, every: &str) -> IntentResult {
    let snapshot = read(viewer, BOARDS);
    let action = snapshot.presentation.offers_for(InstanceId(target)).unwrap()[0]
        .semantics
        .actions[0]
        .clone();
    let composed = action
        .input_form
        .unwrap()
        .compose_payload(
            &action.payload_schema,
            &BTreeMap::from([(CADENCE_FIELD.to_string(), every.to_string())]),
        )
        .unwrap();
    let invocation = invocation(&snapshot, target, every);
    assert_eq!(invocation.payload, composed);
    viewer.invoke(invocation).unwrap()
}

#[test]
fn the_fixture_request_is_what_an_application_sends() {
    let station = station();
    let mut viewer = station.viewer("agent.one");
    viewer.ask(&board("t114"), cadence(900)).unwrap();
    let waiting = station.pending();
    assert_eq!(waiting.len(), 1);
    assert_eq!((waiting[0].app.as_str(), &waiting[0].board), ("agent.one", &board("t114")));
    assert_eq!(waiting[0].every, cadence(900));
    assert!(viewer.ask(&board("t114"), cadence(7)).is_err());
    assert!(viewer.ask(&board("absent"), cadence(900)).is_err());
    assert_eq!(station.pending().len(), 1);
}

fn rejected(result: IntentResult) -> String {
    match result {
        IntentResult::Rejected { reason } => reason,
        other => panic!("expected a refusal, got {other:?}"),
    }
}

#[test]
fn a_recorded_reading_appears_in_the_readings_projection() {
    let station = station();
    let mut viewer = station.viewer("agent.one");
    let before = cards(&mut viewer, READINGS);
    assert_eq!(before[0].badges, ["no reading yet"]);

    station.record(reading("v4-a", 7, 1)).unwrap();
    let after = cards(&mut viewer, READINGS);
    assert_eq!(after[0].title, "Heltec V4 A");
    let shown: Vec<_> = after[0]
        .values
        .iter()
        .map(|value| (value.label.as_str(), value.value.as_str()))
        .collect();
    assert_eq!(
        shown,
        [
            ("Noise floor", "-112 dBm"),
            ("Channel load", "3.25 %"),
            ("Boot", "0000000000000007"),
            ("Sequence", "1"),
            ("Uptime", "1000 ms"),
        ]
    );
    assert_eq!(after[0].badges, ["unsigned"]);
    assert_eq!(after[1].badges, ["no reading yet"]);
}

#[test]
fn only_the_boards_advertise_and_only_the_cadence() {
    let station = station();
    let mut viewer = station.viewer("agent.one");
    assert!(actions(&read(&mut viewer, READINGS)).is_empty());
    assert!(actions(&read(&mut viewer, REQUESTS)).is_empty());

    let boards = read(&mut viewer, BOARDS);
    let advertised = actions(&boards);
    assert_eq!(advertised.len(), 2);
    for action in advertised {
        assert_eq!(action.intent.0, CADENCE_INTENT);
        assert_eq!(action.payload_schema, CADENCE_SCHEMA);
        let form = action.input_form.as_ref().unwrap();
        form.validate().unwrap();
        assert_eq!(form.schema, action.payload_schema);
        let offered: Vec<_> = form.fields[0]
            .choices
            .iter()
            .map(|choice| (choice.value.as_str(), choice.label.as_str()))
            .collect();
        assert_eq!(
            offered,
            [
                ("60s", "Every minute"),
                ("300s", "Every 5 minutes"),
                ("900s", "Every 15 minutes"),
                ("3600s", "Every hour"),
            ]
        );
    }
}

#[test]
fn an_accepted_request_waits_with_its_app_values_and_revision() {
    let station = station();
    let mut viewer = station.viewer("agent.one");
    let observed = read(&mut viewer, BOARDS).scene.revision;
    assert_eq!(ask(&mut viewer, 0, "900s"), IntentResult::Accepted);

    let pending = station.pending();
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].app, "agent.one");
    assert_eq!(pending[0].board, board("v4-a"));
    assert_eq!(pending[0].every, cadence(900));
    assert_eq!(pending[0].asked_at, observed.0);
    assert_eq!(station.cadence(&board("v4-a")), Some(cadence(300)));

    let waiting = cards(&mut viewer, REQUESTS);
    assert_eq!(waiting.len(), 1);
    assert_eq!(waiting[0].title, "Record Heltec V4 A every 15 minutes");
    assert_eq!(waiting[0].values[0].value, "agent.one");
    assert_eq!(cards(&mut viewer, BOARDS)[0].badges, ["1 request waiting"]);
}

#[test]
fn what_the_form_does_not_offer_is_refused_and_nothing_waits() {
    let station = station();
    let mut viewer = station.viewer("agent.one");
    let snapshot = read(&mut viewer, BOARDS);
    let mut refuse = |change: &dyn Fn(&mut IntentInvocation)| {
        let mut invocation = invocation(&snapshot, 0, "900s");
        change(&mut invocation);
        rejected(viewer.invoke(invocation).unwrap())
    };

    let not_offered = refuse(&|i| i.payload = payload(CADENCE_SCHEMA, &[(CADENCE_FIELD, "10s")]));
    assert!(not_offered.contains("10s"), "{not_offered}");
    refuse(&|i| i.payload = payload("station.other/v1", &[(CADENCE_FIELD, "900s")]));
    refuse(&|i| i.payload = payload(CADENCE_SCHEMA, &[]));
    refuse(&|i| {
        i.payload = payload(CADENCE_SCHEMA, &[(CADENCE_FIELD, "900s"), ("board", "t114")]);
    });
    refuse(&|i| i.payload = b"not cbor".to_vec());
    refuse(&|i| i.payload.push(0));
    assert_eq!(
        refuse(&|i| i.intent = "station.reading.record".into()),
        "intent was not advertised by this station"
    );
    refuse(&|i| i.target = InstanceId(9));
    let same = refuse(&|i| i.payload = payload(CADENCE_SCHEMA, &[(CADENCE_FIELD, "300s")]));
    assert_eq!(same, "Heltec V4 A is already recorded every 5 minutes");

    assert!(station.pending().is_empty());
    assert_eq!(read(&mut viewer, BOARDS).scene.revision, snapshot.scene.revision);
}

#[test]
fn a_stale_revision_is_reported_with_the_one_now_current() {
    let station = station();
    let mut viewer = station.viewer("agent.one");
    let snapshot = read(&mut viewer, BOARDS);
    let current = snapshot.scene.revision;

    let mut old = invocation(&snapshot, 0, "900s");
    old.observed_revision = Revision(current.0 - 1);
    let mut rebased = invocation(&snapshot, 0, "900s");
    rebased.observed_epoch = SceneEpoch(snapshot.scene.epoch.0 + 1);
    for invocation in [old, rebased] {
        match viewer.invoke(invocation).unwrap() {
            IntentResult::Stale {
                current_epoch,
                current_revision,
                ..
            } => {
                assert_eq!(current_epoch, snapshot.scene.epoch);
                assert_eq!(current_revision, current);
            },
            other => panic!("expected stale, got {other:?}"),
        }
    }
    assert!(station.pending().is_empty());

    // A reading moves the readings, not the boards an intent is checked against.
    station.record(reading("v4-a", 7, 1)).unwrap();
    assert_eq!(viewer.invoke(invocation(&snapshot, 0, "900s")).unwrap(), IntentResult::Accepted);
}

#[test]
fn approving_changes_the_cadence_and_refusing_changes_nothing() {
    let station = station();
    let mut viewer = station.viewer("agent.one");
    assert_eq!(ask(&mut viewer, 0, "900s"), IntentResult::Accepted);
    assert_eq!(ask(&mut viewer, 1, "60s"), IntentResult::Accepted);
    let [first, second] = station.pending().try_into().unwrap();

    let refused = station.refuse(second.id).unwrap();
    assert_eq!(refused.board, board("t114"));
    assert_eq!(station.cadence(&board("t114")), Some(cadence(300)));
    assert_eq!(station.refuse(second.id), Err(NotWaiting(second.id)));
    assert_eq!(station.approve(second.id), Err(NotWaiting(second.id)));

    let approved = station.approve(first.id).unwrap();
    assert_eq!(approved.board, board("v4-a"));
    assert_eq!(approved.every, cadence(900));
    assert!(approved.superseded.is_empty());
    assert_eq!(station.cadence(&board("v4-a")), Some(cadence(900)));
    assert_eq!(station.approve(first.id), Err(NotWaiting(first.id)));
    assert!(station.pending().is_empty());
    assert_eq!(cards(&mut viewer, BOARDS)[0].values[1].value, "every 15 minutes");
}

#[test]
fn approval_drops_what_was_asked_against_the_old_cadence() {
    let station = station();
    let mut one = station.viewer("agent.one");
    let mut two = station.viewer("agent.two");
    let shared = read(&mut two, BOARDS);
    assert_eq!(ask(&mut one, 0, "900s"), IntentResult::Accepted);

    // The second viewer read the boards before the first request was waiting.
    let late = two.invoke(invocation(&shared, 0, "60s")).unwrap();
    assert!(matches!(late, IntentResult::Stale { .. }), "{late:?}");
    assert_eq!(ask(&mut two, 0, "60s"), IntentResult::Accepted);
    assert_eq!(ask(&mut two, 1, "3600s"), IntentResult::Accepted);
    let [first, second, other] = station.pending().try_into().unwrap();
    assert_eq!(second.app, "agent.two");

    let approved = station.approve(first.id).unwrap();
    assert_eq!(approved.superseded, std::slice::from_ref(&second));
    assert_eq!(station.approve(second.id), Err(NotWaiting(second.id)));
    assert_eq!(station.cadence(&board("v4-a")), Some(cadence(900)));
    assert_eq!(station.pending(), [other]);
}

#[test]
fn no_viewer_call_reaches_the_readings() {
    let station = station();
    station.record(reading("v4-a", 7, 1)).unwrap();
    let held = station.latest(&board("v4-a"));
    let mut viewer = station.viewer("agent.one");
    let readings = read(&mut viewer, READINGS);
    let requests = read(&mut viewer, REQUESTS);

    for snapshot in [&readings, &requests] {
        let reason = rejected(viewer.invoke(invocation(snapshot, 0, "900s")).unwrap());
        assert!(reason.ends_with("are read-only"), "{reason}");
    }
    assert_eq!(ask(&mut viewer, 0, "900s"), IntentResult::Accepted);
    station.approve(station.pending()[0].id).unwrap();

    assert_eq!(read(&mut viewer, READINGS).scene.revision, readings.scene.revision);
    assert_eq!(station.latest(&board("v4-a")), held);
    assert!(station.pending().is_empty());

    let elsewhere = IntentInvocation {
        session: ProjectionSession("station:away:boards".into()),
        ..invocation(&readings, 0, "900s")
    };
    assert!(viewer.invoke(elsewhere).is_err());
    let mut unread = station.viewer("agent.two");
    let boards = read(&mut viewer, BOARDS);
    assert!(unread.invoke(invocation(&boards, 0, "60s")).is_err());
}

#[test]
fn the_station_holds_only_so_many_requests() {
    let station = StationRoute::new(StationConfig {
        max_pending: 1,
        ..StationConfig::new("home")
    })
    .unwrap();
    station.add_board(board("v4-a"), "Heltec V4 A", cadence(300));
    let mut viewer = station.viewer("agent.one");
    assert_eq!(ask(&mut viewer, 0, "900s"), IntentResult::Accepted);
    assert_eq!(
        rejected(ask(&mut viewer, 0, "60s")),
        "too many requests are already waiting for the owner"
    );
    assert_eq!(station.pending().len(), 1);
}

#[test]
fn a_reading_must_be_newer_and_from_a_known_board() {
    let station = station();
    station.record(reading("v4-a", 7, 5)).unwrap();
    assert_eq!(
        station.record(reading("v4-a", 7, 5)),
        Err(RecordError::NotNewer { held: 5, offered: 5 })
    );
    assert_eq!(
        station.record(reading("v4-a", 7, 4)),
        Err(RecordError::NotNewer { held: 5, offered: 4 })
    );
    // A restart begins the sequence again.
    station.record(reading("v4-a", 8, 1)).unwrap();
    assert_eq!(
        station.record(reading("sb2", 1, 1)),
        Err(RecordError::UnknownBoard(board("sb2")))
    );
    assert!(!station.add_board(board("t114"), "Another", cadence(60)));
}

#[test]
fn a_viewer_is_told_when_a_projection_it_read_moves() {
    let station = station();
    let mut viewer = station.viewer("agent.one");
    let readings = read(&mut viewer, READINGS);
    assert_eq!(viewer.poll_notice().unwrap(), None);

    // Unread projections raise nothing.
    let mut other = station.viewer("agent.two");
    assert_eq!(ask(&mut other, 0, "900s"), IntentResult::Accepted);
    assert_eq!(viewer.poll_notice().unwrap(), None);

    station.record(reading("v4-a", 7, 1)).unwrap();
    let notice = viewer.poll_notice().unwrap().unwrap();
    assert_eq!(notice.session, readings.session);
    assert_eq!(notice.revision, Revision(readings.scene.revision.0 + 1));
    assert_eq!(viewer.poll_notice().unwrap(), None);

    let resume = |revision| ResumeRequest {
        session: readings.session.clone(),
        epoch: readings.scene.epoch,
        revision,
        engine_revision: None,
    };
    assert!(matches!(
        viewer.resume(resume(readings.scene.revision)).unwrap(),
        ResumeReply::Snapshot(_)
    ));
    assert!(matches!(
        viewer.resume(resume(notice.revision)).unwrap(),
        ResumeReply::Current(_)
    ));
}

#[test]
fn removing_a_board_takes_its_reading_and_its_requests() {
    let station = station();
    station.record(reading("t114", 2, 1)).unwrap();
    let mut viewer = station.viewer("agent.one");
    assert_eq!(ask(&mut viewer, 1, "60s"), IntentResult::Accepted);
    assert!(station.remove_board(&board("t114")));
    assert!(!station.remove_board(&board("t114")));
    assert!(station.pending().is_empty());
    assert_eq!(station.latest(&board("t114")), None);
    assert_eq!(cards(&mut viewer, READINGS).len(), 1);
}

#[test]
fn the_route_serves_over_a_carrier() {
    let station = station();
    let mut carrier = LocalCarrier::new(station.viewer("agent.one"), |viewer: &mut Viewer, r| {
        viewer.resume(r)
    });
    let CarrierResponseBody::Descriptor(descriptor) =
        carrier.request(CarrierRequestBody::Discover).unwrap()
    else {
        panic!("expected a descriptor");
    };
    assert_eq!(descriptor.label, "Station home");
    let labels: Vec<_> = descriptor.projections.iter().map(|p| p.label.as_str()).collect();
    assert_eq!(labels, ["Readings", "Boards", "Waiting requests"]);
    assert_eq!(descriptor.projections[BOARDS].request.version, ProtocolVersion::V1);

    let CarrierResponseBody::Snapshot(boards) = carrier
        .request(CarrierRequestBody::Snapshot(descriptor.projections[BOARDS].request.clone()))
        .unwrap()
    else {
        panic!("expected a snapshot");
    };
    let reply = carrier
        .request(CarrierRequestBody::Intent(invocation(&boards, 1, "3600s")))
        .unwrap();
    assert_eq!(reply, CarrierResponseBody::Intent(IntentResult::Accepted));
    assert_eq!(station.pending()[0].board, board("t114"));
}

#[test]
fn a_station_needs_a_name_cadences_and_room() {
    let config = || StationConfig::new("home");
    let refused = |config| StationRoute::new(config).err();
    assert_eq!(refused(StationConfig::new("")), Some(ConfigError::EmptyName));
    assert_eq!(
        refused(StationConfig { cadences: Vec::new(), ..config() }),
        Some(ConfigError::NoCadences)
    );
    assert_eq!(
        refused(StationConfig { cadences: vec![cadence(60), cadence(60)], ..config() }),
        Some(ConfigError::DuplicateCadence(cadence(60)))
    );
    assert_eq!(
        refused(StationConfig { max_pending: 0, ..config() }),
        Some(ConfigError::NoRoomForRequests)
    );
    assert_eq!(Cadence::parse("300s"), Some(cadence(300)));
    for bad in ["", "s", "0s", "05s", "5", "5m", "-5s", "5 s"] {
        assert_eq!(Cadence::parse(bad), None, "{bad}");
    }
    assert_eq!(cadence(90).label(), "Every 90 seconds");
    assert_eq!(cadence(7200).label(), "Every 2 hours");
}

mod seal;
