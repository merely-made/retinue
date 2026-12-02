// Copyright 2026 Mark Alan Boykin
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.
// SPDX-License-Identifier: MPL-2.0

//! The station's three projections, each a column of cards.

use std::collections::BTreeMap;

use chirograph::{
    AdvertisedAction, BoundsRelationship, CachePolicy, CardValueV1, ContentHash, PortableCardV1,
    PresentationBinding, PresentationCapability, PresentationCodec, PresentationKey,
    PresentationManifest, PresentationOffer, PresentationSemantics, ProjectionSession,
    ProjectionSnapshot, ProtocolVersion, Revision, SceneEpoch, SceneSnapshot, SemanticRole,
};
use sceno::{
    Footprint, InstanceId, ProjectedItem, Representation, Scene, Size2, SourceIx, SourceRef,
    Transform2,
};

use crate::cadence;
use crate::station::{Board, State};

/// The station never rebases its scenes.
pub(crate) const EPOCH: SceneEpoch = SceneEpoch(1);
const ADAPTER: &str = "station-route";
const CARD: Size2 = Size2 { w: 320.0, h: 160.0 };
const ROW: f32 = 176.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    /// Each board's latest reading. Advertises nothing.
    Readings,
    /// Each board's cadence, with the action that asks to change it.
    Boards,
    /// What waits for the owner. Advertises nothing.
    Requests,
}

impl Kind {
    pub(crate) const ALL: [Self; 3] = [Self::Readings, Self::Boards, Self::Requests];

    const fn slug(self) -> &'static str {
        match self {
            Self::Readings => "readings",
            Self::Boards => "boards",
            Self::Requests => "requests",
        }
    }

    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::Readings => "Readings",
            Self::Boards => "Boards",
            Self::Requests => "Waiting requests",
        }
    }

    pub(crate) fn session(self, station: &str) -> ProjectionSession {
        ProjectionSession(format!("station:{station}:{}", self.slug()))
    }

    pub(crate) fn of(station: &str, session: &ProjectionSession) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|kind| kind.session(station) == *session)
    }

    pub(crate) const fn revision(self, state: &State) -> Revision {
        match self {
            Self::Readings => Revision(state.readings_revision),
            Self::Boards | Self::Requests => Revision(state.control_revision),
        }
    }
}

pub(crate) struct Built {
    pub(crate) snapshot: ProjectionSnapshot,
    pub(crate) resources: BTreeMap<ContentHash, Vec<u8>>,
}

struct Entry {
    source: String,
    card: PortableCardV1,
    actions: Vec<AdvertisedAction>,
    /// Bytes the card points to, fetched like the card itself.
    media: Option<Vec<u8>>,
}

fn value(label: &str, value: impl Into<String>) -> CardValueV1 {
    CardValueV1 {
        label: label.into(),
        value: value.into(),
    }
}

/// Two decimals at most, without trailing zeros.
fn number(value: f64) -> String {
    let text = format!("{value:.2}");
    text.trim_end_matches('0').trim_end_matches('.').to_string()
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// A board's latest reading, and the signed reading the card points to. A
/// signature is checked against the station's name and the reading held
/// before the card says "signed".
fn reading_card(station: &str, board: &Board) -> (PortableCardV1, Option<Vec<u8>>) {
    let label = &board.label;
    let Some(reading) = &board.latest else {
        let card = PortableCardV1 {
            title: label.into(),
            values: Vec::new(),
            badges: vec!["no reading yet".into()],
            media: Vec::new(),
        };
        return (card, None);
    };
    let mut values: Vec<_> = reading
        .measures
        .iter()
        .map(|measure| {
            value(
                &measure.name,
                format!("{} {}", number(measure.value), measure.unit),
            )
        })
        .collect();
    values.extend([
        value("Boot", format!("{:016x}", reading.boot)),
        value("Sequence", reading.sequence.to_string()),
        value("Uptime", format!("{} ms", reading.uptime_ms)),
    ]);
    let verified = board.signed.as_ref().map(|signed| {
        let holds = signed
            .open()
            .is_ok_and(|(by, covered)| by == station && covered == *reading);
        holds.then(|| signed.to_bytes().ok()).flatten().map(|bytes| (signed.key, bytes))
    });
    let (badge, media) = match verified {
        None => ("unsigned", None),
        Some(None) => ("signature does not verify", None),
        Some(Some((key, bytes))) => {
            values.push(value("Signed by", hex(&key)));
            ("signed", Some(bytes))
        },
    };
    let card = PortableCardV1 {
        title: label.into(),
        values,
        badges: vec![badge.into()],
        media: Vec::new(),
    };
    (card, media)
}

fn entries(state: &State, kind: Kind) -> Vec<Entry> {
    match kind {
        Kind::Readings => state
            .boards
            .iter()
            .map(|board| {
                let (card, media) = reading_card(&state.config.name, board);
                Entry {
                    source: board.id.0.clone(),
                    card,
                    actions: Vec::new(),
                    media,
                }
            })
            .collect(),
        Kind::Boards => state
            .boards
            .iter()
            .map(|board| {
                let waiting = state
                    .pending
                    .iter()
                    .filter(|pending| pending.board == board.id)
                    .count();
                Entry {
                    source: board.id.0.clone(),
                    card: PortableCardV1 {
                        title: board.label.clone(),
                        values: vec![
                            value("Board", board.id.0.clone()),
                            value("Recorded", board.cadence.label().to_lowercase()),
                        ],
                        badges: match waiting {
                            0 => Vec::new(),
                            1 => vec!["1 request waiting".into()],
                            count => vec![format!("{count} requests waiting")],
                        },
                        media: Vec::new(),
                    },
                    actions: vec![cadence::action(&state.config.cadences)],
                    media: None,
                }
            })
            .collect(),
        Kind::Requests => state
            .pending
            .iter()
            .map(|pending| {
                let board = state
                    .board(&pending.board)
                    .map_or(pending.board.0.as_str(), |board| board.label.as_str());
                Entry {
                    source: format!("request-{}", pending.id.0),
                    card: PortableCardV1 {
                        title: format!(
                            "Record {board} {}",
                            pending.every.label().to_lowercase()
                        ),
                        values: vec![
                            value("Asked by", pending.app.clone()),
                            value("Board", pending.board.0.clone()),
                            value("Every", pending.every.value()),
                            value("Request", pending.id.0.to_string()),
                        ],
                        badges: vec!["waiting for the owner".into()],
                        media: Vec::new(),
                    },
                    actions: Vec::new(),
                    media: None,
                }
            })
            .collect(),
    }
}

/// The projection as it stands, and the card bytes it discloses.
pub(crate) fn build(
    state: &State,
    kind: Kind,
    version: ProtocolVersion,
) -> Result<Built, String> {
    let mut scene = Scene::new();
    let mut presentation = PresentationManifest::default();
    let mut resources = BTreeMap::new();
    for (index, mut entry) in entries(state, kind).into_iter().enumerate() {
        if let Some(media) = entry.media.take() {
            let address = ContentHash::of(&media);
            entry.card.media.push(address);
            resources.insert(address, media);
        }
        let bytes = serde_json::to_vec(&entry.card)
            .map_err(|error| format!("could not encode a station card: {error}"))?;
        let resource = ContentHash::of(&bytes);
        let instance =
            u32::try_from(index).map_err(|_| "the station has too many cards".to_string())?;
        scene.sources.push(SourceRef::new(ADAPTER, entry.source));
        scene.items.push(ProjectedItem {
            source: SourceIx(instance),
            space: Scene::WORLD,
            transform: Transform2::translation(0.0, ROW * index as f32),
            footprint: Footprint::Rect { size: CARD },
            representation: Representation::Card,
            layer: 0,
            visible: true,
            hit: None,
            channels: Vec::new(),
        });
        let key = PresentationKey(format!("{}:{index}", kind.slug()));
        presentation.bindings.push(PresentationBinding {
            instance: InstanceId(instance),
            key: key.clone(),
        });
        presentation.offers.insert(
            key,
            vec![PresentationOffer {
                codec: PresentationCodec::PortableCardV1,
                resource,
                byte_size: bytes.len() as u64,
                requires: PresentationCapability::PortableCard,
                semantics: PresentationSemantics {
                    label: entry.card.title.clone(),
                    role: SemanticRole::Article,
                    bounds: BoundsRelationship::FitWithinFootprint,
                    actions: entry.actions,
                },
            }],
        );
        resources.insert(resource, bytes);
    }
    let revision = kind.revision(state);
    scene.generation = revision.0;
    let scene = SceneSnapshot::from_dense(EPOCH, revision, scene)
        .map_err(|error| format!("invalid station scene: {error:?}"))?;
    Ok(Built {
        snapshot: ProjectionSnapshot {
            version,
            session: kind.session(&state.config.name),
            scene,
            presentation,
            cache_policy: CachePolicy::default(),
        },
        resources,
    })
}
