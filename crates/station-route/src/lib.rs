// Copyright 2026 Mark Alan Boykin
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.
// SPDX-License-Identifier: MPL-2.0

#![forbid(unsafe_code)]

//! A household station as a Graphshell route endpoint (station route plan,
//! SR1).
//!
//! A [`StationRoute`] is the station's side: it adds boards, records their
//! readings, reads each board's collection cadence, and approves or refuses
//! what is waiting. A [`Viewer`] is one admitted application's side: three
//! projections (readings, boards, requests) and one advertised action on the
//! boards, [`CADENCE_INTENT`], whose form offers the station's configured
//! intervals and nothing else.
//!
//! An accepted cadence request changes nothing. It waits, with the name of
//! the application that asked, until the station approves or refuses it;
//! approval is a call on [`StationRoute`] and is not on the route (D1). No
//! viewer call reaches the readings.
//!
//! A station made with [`StationRoute::signed`] signs each reading it
//! records. The reading's card then points to a [`SignedReading`] any viewer
//! can fetch and check.
//!
//! With the `serve` feature, [`serve`] offers the route at Djinn's door and
//! answers one [`Viewer`] per application Djinn admits.

mod cadence;
#[cfg(any(test, feature = "fixture"))]
mod fixture;
mod projection;
mod seal;
#[cfg(feature = "serve")]
mod serve;
mod station;
mod viewer;

pub use cadence::{CADENCE_FIELD, CADENCE_INTENT, CADENCE_SCHEMA, Cadence};
pub use seal::{READING_CONTEXT, ReadingSigner, SealError, SignedReading};
#[cfg(feature = "serve")]
pub use serve::{Offer, ServeError, offering, serve, viewer_name};
pub use station::{
    Approved, BoardId, ConfigError, Measure, NotWaiting, Pending, Reading, RecordError, RequestId,
    StationConfig, StationRoute,
};
pub use viewer::Viewer;

#[cfg(test)]
mod tests;
