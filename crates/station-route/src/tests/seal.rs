// Copyright 2026 Mark Alan Boykin
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.
// SPDX-License-Identifier: MPL-2.0

use std::sync::Arc;

use ed25519_dalek::{Signer, SigningKey};

use super::*;

/// How a test signer departs from signing what it is given.
#[derive(Clone, Copy, PartialEq)]
enum Fault {
    None,
    /// Signs something else entirely.
    Lies,
    /// Signs the record without the context before it.
    DropsContext,
}

struct Key {
    key: SigningKey,
    fault: Fault,
}

impl ReadingSigner for Key {
    fn key(&self) -> [u8; 32] {
        self.key.verifying_key().to_bytes()
    }

    fn attestation(&self) -> Vec<u8> {
        b"whose key this is".to_vec()
    }

    fn sign(&self, message: &[u8]) -> Result<[u8; 64], SealError> {
        let message = match self.fault {
            Fault::None => message,
            Fault::Lies => b"another message",
            Fault::DropsContext => &message[READING_CONTEXT.len()..],
        };
        Ok(self.key.sign(message).to_bytes())
    }
}

fn signer(seed: u8, fault: Fault) -> Arc<Key> {
    Arc::new(Key {
        key: SigningKey::from_bytes(&[seed; 32]),
        fault,
    })
}

fn signing_station(seed: u8, fault: Fault) -> StationRoute {
    let station = StationRoute::signed(StationConfig::new("home"), signer(seed, fault)).unwrap();
    station.add_board(board("v4-a"), "Heltec V4 A", cadence(300));
    station.add_board(board("t114"), "T114", cadence(300));
    station
}

fn signed(station: &StationRoute, name: &str) -> SignedReading {
    station.latest_signed(&board(name)).unwrap()
}

#[test]
fn a_viewer_can_fetch_and_check_what_the_station_signed() {
    let station = signing_station(7, Fault::None);
    station.record(reading("v4-a", 7, 1)).unwrap();
    let mut viewer = station.viewer("agent.one");
    let snapshot = read(&mut viewer, READINGS);
    let card = &cards(&mut viewer, READINGS)[0];
    let key = signer(7, Fault::None).key();

    assert_eq!(card.badges, ["signed"]);
    let by = card.values.iter().find(|value| value.label == "Signed by").unwrap();
    assert_eq!(by.value, key.iter().map(|byte| format!("{byte:02x}")).collect::<String>());
    assert_eq!(card.media.len(), 1);

    let fetched = viewer
        .resource(ResourceRequest {
            session: snapshot.session,
            resource: card.media[0],
        })
        .unwrap();
    let travelled = SignedReading::from_bytes(&fetched.bytes).unwrap();
    assert_eq!(travelled, signed(&station, "v4-a"));
    assert_eq!(travelled.key, key);
    assert_eq!(travelled.attestation, b"whose key this is");
    assert_eq!(travelled.open().unwrap(), ("home".to_string(), reading("v4-a", 7, 1)));

    // The board with no reading and a station that does not sign say so.
    assert_eq!(cards(&mut viewer, READINGS)[1].badges, ["no reading yet"]);
    assert_eq!(super::station().latest_signed(&board("v4-a")), None);
}

#[test]
fn an_altered_or_reassigned_reading_does_not_verify() {
    let station = signing_station(7, Fault::None);
    station.record(reading("v4-a", 7, 1)).unwrap();
    station.record(reading("t114", 7, 1)).unwrap();
    let good = signed(&station, "v4-a");
    let other = signed(&station, "t114");
    good.open().unwrap();

    let mut altered = good.clone();
    let last = altered.record.len() - 1;
    altered.record[last] ^= 1;
    assert_eq!(altered.open(), Err(SealError::BadSignature));

    // One board's signature under another board's record.
    let reassigned = SignedReading {
        record: other.record.clone(),
        ..good.clone()
    };
    assert_eq!(reassigned.open(), Err(SealError::BadSignature));

    // The same reading recorded by a station holding another key.
    let elsewhere = signing_station(8, Fault::None);
    elsewhere.record(reading("v4-a", 7, 1)).unwrap();
    let claimed = SignedReading {
        key: good.key,
        ..signed(&elsewhere, "v4-a")
    };
    assert_eq!(claimed.open(), Err(SealError::BadSignature));
    // No other key opens it, whether or not the bytes are a point at all.
    let strangers: Vec<_> = (0..=u8::MAX)
        .map(|first| {
            let mut key = [0; 32];
            key[0] = first;
            SignedReading { key, ..good.clone() }.open()
        })
        .collect();
    assert!(strangers.iter().all(Result::is_err));
    assert!(strangers.contains(&Err(SealError::BadKey)));
    assert!(strangers.contains(&Err(SealError::BadSignature)));

    let mut bytes = good.to_bytes().unwrap();
    assert_eq!(SignedReading::from_bytes(&bytes).unwrap(), good);
    bytes.push(0);
    assert!(matches!(SignedReading::from_bytes(&bytes), Err(SealError::Malformed(_))));
}

#[test]
fn the_signature_covers_the_boot_the_sequence_the_uptime_and_the_values() {
    let key = signer(7, Fault::None);
    let seal = |reading: &Reading| SignedReading::seal("home", reading, key.as_ref()).unwrap();
    let base = reading("v4-a", 7, 5);
    let sealed = seal(&base);

    let variants = [
        Reading { boot: 8, ..base.clone() },
        Reading { sequence: 6, ..base.clone() },
        Reading { uptime_ms: 5001, ..base.clone() },
        Reading { board: board("t114"), ..base.clone() },
        Reading {
            measures: vec![Measure::new("Noise floor", -111.0, "dBm")],
            ..base.clone()
        },
    ];
    for variant in &variants {
        let replayed = SignedReading {
            record: seal(variant).record,
            ..sealed.clone()
        };
        assert_eq!(replayed.open(), Err(SealError::BadSignature), "{variant:?}");
    }
    // The station's name is covered too.
    let away = SignedReading::seal("away", &base, key.as_ref()).unwrap();
    assert_ne!(away.signature, sealed.signature);
    assert_eq!(away.open().unwrap().0, "away");
}

#[test]
fn a_reading_whose_signature_fails_is_not_shown_as_signed() {
    for fault in [Fault::Lies, Fault::DropsContext] {
        let station = signing_station(7, fault);
        station.record(reading("v4-a", 7, 1)).unwrap();
        assert_eq!(signed(&station, "v4-a").open(), Err(SealError::BadSignature));

        let mut viewer = station.viewer("agent.one");
        let card = &cards(&mut viewer, READINGS)[0];
        assert_eq!(card.badges, ["signature does not verify"]);
        assert!(card.media.is_empty());
        assert!(card.values.iter().all(|value| value.label != "Signed by"));
    }
    // The same path with an honest signer, in the same run.
    let station = signing_station(7, Fault::None);
    station.record(reading("v4-a", 7, 1)).unwrap();
    assert_eq!(cards(&mut station.viewer("agent.one"), READINGS)[0].badges, ["signed"]);
}

#[test]
fn a_newer_reading_brings_its_own_signature() {
    let station = signing_station(7, Fault::None);
    station.record(reading("v4-a", 7, 1)).unwrap();
    let first = signed(&station, "v4-a");
    station.record(reading("v4-a", 7, 2)).unwrap();
    let second = signed(&station, "v4-a");
    assert_ne!(first.signature, second.signature);
    assert_eq!(second.open().unwrap().1.sequence, 2);

    // A refused reading leaves the held one and its signature alone.
    let not_a_number = Reading {
        measures: vec![Measure::new("Noise floor", f64::NAN, "dBm")],
        ..reading("v4-a", 7, 3)
    };
    assert_eq!(
        station.record(not_a_number),
        Err(RecordError::NotFinite("Noise floor".into()))
    );
    assert_eq!(signed(&station, "v4-a"), second);
}
