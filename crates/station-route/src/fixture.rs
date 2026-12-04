// Copyright 2026 Mark Alan Boykin
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.
// SPDX-License-Identifier: MPL-2.0

//! What an application does to ask for a cadence, for a host's tests: read
//! the boards, compose the advertised form, invoke the advertised intent.

use std::collections::BTreeMap;

use chirograph::{IntentInvocation, IntentResult};
use graphshell_endpoint::{IntentSink, ProjectionCatalog, ProjectionSource};
use sceno::InstanceId;

use crate::projection::Kind;
use crate::{BoardId, CADENCE_FIELD, Cadence, Viewer};

impl Viewer {
    /// Ask for `board` to be recorded `every`, the way an admitted
    /// application would.
    ///
    /// # Errors
    /// When the board is not offered, or the station refuses, with its reason.
    pub fn ask(&mut self, board: &BoardId, every: Cadence) -> Result<(), String> {
        let (session, index) = {
            let state = self.station.lock();
            let index = state
                .boards
                .iter()
                .position(|held| &held.id == board)
                .ok_or_else(|| format!("no board named {}", board.0))?;
            (Kind::Boards.session(&state.config.name), index)
        };
        let request = self
            .describe()
            .projections
            .into_iter()
            .map(|offer| offer.request)
            .find(|request| request.session == session)
            .ok_or("the boards are not offered")?;
        let snapshot = self.snapshot(request)?;
        let target = InstanceId(u32::try_from(index).map_err(|error| error.to_string())?);
        let action = snapshot
            .presentation
            .offers_for(target)
            .and_then(|offers| offers.first())
            .and_then(|offer| offer.semantics.actions.first())
            .ok_or("the board advertises no action")?
            .clone();
        let payload = action
            .compose_payload(&BTreeMap::from([(CADENCE_FIELD.to_string(), every.value())]))
            .map_err(|error| format!("{error:?}"))?;
        let invocation = IntentInvocation {
            session: snapshot.session.clone(),
            target,
            observed_epoch: snapshot.scene.epoch,
            observed_revision: snapshot.scene.revision,
            intent: action.intent.0,
            payload,
        };
        match self.invoke(invocation)? {
            IntentResult::Accepted => Ok(()),
            IntentResult::Rejected { reason } => Err(reason),
            IntentResult::Stale { .. } => Err("the boards changed while asking".into()),
        }
    }
}
