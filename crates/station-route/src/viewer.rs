// Copyright 2026 Mark Alan Boykin
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.
// SPDX-License-Identifier: MPL-2.0

//! One admitted application's endpoint on the station.

use std::collections::BTreeMap;

use chirograph::{
    CarrierNotice, ContentHash, EndpointDescriptor, IntentInvocation, IntentResult,
    ProjectionOffer, ProjectionRequest, ProjectionSession, ProjectionSnapshot, ProtocolVersion,
    ResourceRequest, ResourceResponse, ResumeReply, ResumeRequest, Revision, keyframe_reply,
};
use graphshell_endpoint::{
    IntentSink, PresentationSource, ProjectionCatalog, ProjectionNoticeSource, ProjectionSource,
    ResumableProjectionSource,
};
use sceno::{Arrangement, Score};

use crate::cadence::{self, CADENCE_INTENT};
use crate::projection::{self, EPOCH, Kind};
use crate::station::StationRoute;

/// A projection this viewer has read.
struct Open {
    version: ProtocolVersion,
    /// The revision this viewer was last shown or told of.
    announced: Revision,
    /// The card bytes its last snapshot disclosed.
    resources: BTreeMap<ContentHash, Vec<u8>>,
}

/// What one application reads and asks through. It can ask for a cadence; it
/// cannot record a reading, and it cannot approve.
pub struct Viewer {
    pub(crate) station: StationRoute,
    app: String,
    open: BTreeMap<ProjectionSession, Open>,
}

impl Viewer {
    pub(crate) const fn new(station: StationRoute, app: String) -> Self {
        Self {
            station,
            app,
            open: BTreeMap::new(),
        }
    }

    /// The name this viewer's requests are recorded under.
    pub fn app(&self) -> &str {
        &self.app
    }

    fn keyframe(
        &mut self,
        session: &ProjectionSession,
        version: ProtocolVersion,
    ) -> Result<ProjectionSnapshot, String> {
        let state = self.station.lock();
        let kind = Kind::of(&state.config.name, session)
            .ok_or_else(|| "request names a projection this station does not offer".to_string())?;
        let built = projection::build(&state, kind, version)?;
        self.open.insert(
            session.clone(),
            Open {
                version,
                announced: built.snapshot.scene.revision,
                resources: built.resources,
            },
        );
        Ok(built.snapshot)
    }
}

impl ProjectionCatalog for Viewer {
    fn describe(&self) -> EndpointDescriptor {
        let state = self.station.lock();
        EndpointDescriptor {
            label: state.config.label.clone(),
            projections: Kind::ALL
                .into_iter()
                .map(|kind| ProjectionOffer {
                    label: kind.label().into(),
                    request: ProjectionRequest {
                        version: ProtocolVersion::V1,
                        session: kind.session(&state.config.name),
                        score: Score::new(Arrangement::Spiral(Default::default())),
                    },
                })
                .collect(),
        }
    }
}

impl ProjectionSource for Viewer {
    type Error = String;

    fn snapshot(&mut self, request: ProjectionRequest) -> Result<ProjectionSnapshot, String> {
        self.keyframe(&request.session, request.version)
    }
}

impl ResumableProjectionSource for Viewer {
    type Error = String;

    fn resume(&mut self, request: ResumeRequest) -> Result<ResumeReply, String> {
        let version = self
            .open
            .get(&request.session)
            .map_or(ProtocolVersion::V1, |open| open.version);
        let keyframe = self.keyframe(&request.session, version)?;
        Ok(keyframe_reply(&request, keyframe))
    }
}

impl ProjectionNoticeSource for Viewer {
    type Error = String;

    fn poll_notice(&mut self) -> Result<Option<CarrierNotice>, String> {
        let state = self.station.lock();
        for (session, open) in &mut self.open {
            let Some(kind) = Kind::of(&state.config.name, session) else {
                continue;
            };
            let revision = kind.revision(&state);
            if revision > open.announced {
                open.announced = revision;
                return Ok(Some(CarrierNotice {
                    session: session.clone(),
                    epoch: EPOCH,
                    revision,
                }));
            }
        }
        Ok(None)
    }
}

impl PresentationSource for Viewer {
    type Error = String;

    fn resource(&mut self, request: ResourceRequest) -> Result<ResourceResponse, String> {
        let bytes = self
            .open
            .get(&request.session)
            .and_then(|open| open.resources.get(&request.resource))
            .cloned()
            .ok_or_else(|| "resource was not disclosed by this station session".to_string())?;
        Ok(ResourceResponse {
            session: request.session,
            resource: request.resource,
            bytes,
        })
    }
}

fn rejected(reason: impl Into<String>) -> IntentResult {
    IntentResult::Rejected {
        reason: reason.into(),
    }
}

impl IntentSink for Viewer {
    type Error = String;

    fn invoke(&mut self, intent: IntentInvocation) -> Result<IntentResult, String> {
        let mut state = self.station.lock();
        match Kind::of(&state.config.name, &intent.session) {
            Some(Kind::Boards) => {},
            Some(kind) => {
                return Ok(rejected(format!(
                    "the station's {} are read-only",
                    kind.label().to_lowercase()
                )));
            },
            None => return Err("intent names a session this station does not offer".into()),
        }
        if !self.open.contains_key(&intent.session) {
            return Err("intent arrived before a snapshot of the station's boards".into());
        }
        let current = Kind::Boards.revision(&state);
        if intent.observed_epoch != EPOCH || intent.observed_revision != current {
            return Ok(IntentResult::stale(EPOCH, current));
        }
        if intent.intent != CADENCE_INTENT {
            return Ok(rejected("intent was not advertised by this station"));
        }
        let every = match cadence::requested(&state.config.cadences, &intent.payload) {
            Ok(every) => every,
            Err(reason) => return Ok(rejected(reason)),
        };
        Ok(match state.ask(&self.app, intent.target.0 as usize, every) {
            Ok(()) => IntentResult::Accepted,
            Err(reason) => rejected(reason),
        })
    }
}
