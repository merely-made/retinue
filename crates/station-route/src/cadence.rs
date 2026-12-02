// Copyright 2026 Mark Alan Boykin
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.
// SPDX-License-Identifier: MPL-2.0

//! How often the station samples and records a board, and the one action
//! that asks to change it.

use std::collections::BTreeMap;
use std::time::Duration;

use chirograph::{
    ActionFormChoiceV1, ActionFormFieldV1, ActionFormV1, AdvertisedAction, IntentEffect,
    IntentReference,
};

/// The intent a viewer invokes to ask for another cadence.
pub const CADENCE_INTENT: &str = "station.cadence.set";
/// The payload schema that intent's form composes.
pub const CADENCE_SCHEMA: &str = "station.cadence/v1";
/// The form's one field.
pub const CADENCE_FIELD: &str = "every";

/// A collection interval in whole seconds, never zero.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Cadence(u32);

impl Cadence {
    /// `None` for zero.
    pub const fn from_secs(secs: u32) -> Option<Self> {
        if secs == 0 { None } else { Some(Self(secs)) }
    }

    pub const fn secs(self) -> u32 {
        self.0
    }

    pub const fn duration(self) -> Duration {
        Duration::from_secs(self.0 as u64)
    }

    /// The exact value the form offers and a payload carries: `300s`.
    pub fn value(self) -> String {
        format!("{}s", self.0)
    }

    /// Reads back a [`value`](Self::value); anything else is `None`.
    pub fn parse(value: &str) -> Option<Self> {
        let secs = value.strip_suffix('s')?;
        if secs.is_empty() || secs.starts_with('0') || !secs.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        Self::from_secs(secs.parse().ok()?)
    }

    /// What a person reads: "Every 5 minutes".
    pub fn label(self) -> String {
        let (count, unit) = match self.0 {
            secs if secs % 3600 == 0 => (secs / 3600, "hour"),
            secs if secs % 60 == 0 => (secs / 60, "minute"),
            secs => (secs, "second"),
        };
        if count == 1 {
            format!("Every {unit}")
        } else {
            format!("Every {count} {unit}s")
        }
    }
}

pub(crate) fn form(choices: &[Cadence]) -> ActionFormV1 {
    ActionFormV1::new(CADENCE_SCHEMA).with_field(
        ActionFormFieldV1::choice(
            CADENCE_FIELD,
            "Record every",
            choices
                .iter()
                .map(|cadence| ActionFormChoiceV1::new(cadence.value(), cadence.label())),
        )
        .with_description("How often the station samples and records this board."),
    )
}

pub(crate) fn action(choices: &[Cadence]) -> AdvertisedAction {
    AdvertisedAction {
        intent: IntentReference(CADENCE_INTENT.into()),
        label: "Change how often this board is recorded".into(),
        explanation: "Asks the station to sample and record this board at another interval. \
                      The request waits until the station's owner approves or refuses it."
            .into(),
        payload_schema: CADENCE_SCHEMA.into(),
        input_form: Some(form(choices)),
        effect: IntentEffect::ExternalEffect,
        icon: None,
    }
}

/// The cadence a payload asks for, or why it is not one this station's form
/// composes. The payload must be byte for byte what the form writes.
pub(crate) fn requested(choices: &[Cadence], payload: &[u8]) -> Result<Cadence, String> {
    let mut values: BTreeMap<String, String> = chirograph::wire::decode(payload)
        .map_err(|error| format!("payload does not match {CADENCE_SCHEMA}: {error}"))?;
    if values.remove("schema").as_deref() != Some(CADENCE_SCHEMA) {
        return Err(format!("payload does not name {CADENCE_SCHEMA}"));
    }
    let composed = form(choices)
        .compose_payload(CADENCE_SCHEMA, &values)
        .map_err(|error| error.to_string())?;
    if composed != payload {
        return Err(format!("payload is not the form's own {CADENCE_SCHEMA} encoding"));
    }
    values
        .get(CADENCE_FIELD)
        .and_then(|value| Cadence::parse(value))
        .ok_or_else(|| format!("payload carries no {CADENCE_FIELD}"))
}
