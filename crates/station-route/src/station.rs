// Copyright 2026 Mark Alan Boykin
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.
// SPDX-License-Identifier: MPL-2.0

//! The station's own side: boards, their readings and cadences, and the
//! requests waiting for the owner.

use std::fmt;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use crate::cadence::Cadence;
use crate::seal::{ReadingSigner, SealError, SignedReading};
use crate::viewer::Viewer;

/// The station's name for an attached board.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct BoardId(pub String);

/// One measured quantity, such as a noise floor in dBm.
#[derive(Clone, Debug, PartialEq)]
pub struct Measure {
    pub name: String,
    pub value: f64,
    pub unit: String,
}

impl Measure {
    pub fn new(name: impl Into<String>, value: f64, unit: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            value,
            unit: unit.into(),
        }
    }
}

/// What one board reported at one moment of its own uptime.
#[derive(Clone, Debug, PartialEq)]
pub struct Reading {
    pub board: BoardId,
    /// Changes when the board restarts.
    pub boot: u64,
    /// Rises within one boot.
    pub sequence: u64,
    pub uptime_ms: u64,
    pub measures: Vec<Measure>,
}

/// Names one waiting request for as long as the station runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct RequestId(pub u64);

/// A cadence request a viewer made and the owner has not answered.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pending {
    pub id: RequestId,
    /// The application the viewer was admitted as.
    pub app: String,
    pub board: BoardId,
    pub every: Cadence,
    /// The boards revision the viewer had read when it asked.
    pub asked_at: u64,
}

/// What an approval did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Approved {
    pub board: BoardId,
    pub every: Cadence,
    /// Other requests for the same board, dropped because the cadence they
    /// were asked against is gone.
    pub superseded: Vec<Pending>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ConfigError {
    EmptyName,
    NoCadences,
    DuplicateCadence(Cadence),
    NoRoomForRequests,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RecordError {
    UnknownBoard(BoardId),
    /// Same boot, and a sequence no later than the reading already held.
    NotNewer { held: u64, offered: u64 },
    /// The named measure is not a finite number.
    NotFinite(String),
    /// The station could not sign the reading.
    Unsigned(SealError),
}

/// The request was never asked, was already answered, or was dropped when
/// another request changed its board's cadence.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NotWaiting(pub RequestId);

impl fmt::Display for ConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptyName => f.write_str("the station has no name"),
            Self::NoCadences => f.write_str("the station offers no cadence"),
            Self::DuplicateCadence(cadence) => {
                write!(f, "the station offers {} twice", cadence.value())
            },
            Self::NoRoomForRequests => f.write_str("the station can hold no waiting request"),
        }
    }
}

impl fmt::Display for RecordError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnknownBoard(board) => write!(f, "no board named {}", board.0),
            Self::NotNewer { held, offered } => {
                write!(f, "reading {offered} is not newer than reading {held}")
            },
            Self::NotFinite(name) => write!(f, "{name} is not a finite number"),
            Self::Unsigned(error) => write!(f, "the reading could not be signed: {error}"),
        }
    }
}

impl fmt::Display for NotWaiting {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "request {} is not waiting", self.0.0)
    }
}

impl std::error::Error for ConfigError {}
impl std::error::Error for RecordError {}
impl std::error::Error for NotWaiting {}

/// What the station is set up with. Every value here is the owner's.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StationConfig {
    /// Names the route's sessions.
    pub name: String,
    /// What a viewer sees the endpoint called.
    pub label: String,
    /// The intervals the cadence form offers, in the order shown.
    pub cadences: Vec<Cadence>,
    /// How many requests may wait at once; the next is refused.
    pub max_pending: usize,
}

impl StationConfig {
    /// A station offering one minute, five minutes, fifteen minutes and one
    /// hour (station-route D2).
    pub fn new(name: impl Into<String>) -> Self {
        let name = name.into();
        Self {
            label: format!("Station {name}"),
            name,
            cadences: [60, 300, 900, 3600]
                .into_iter()
                .filter_map(Cadence::from_secs)
                .collect(),
            max_pending: 8,
        }
    }

    fn check(&self) -> Result<(), ConfigError> {
        if self.name.is_empty() {
            return Err(ConfigError::EmptyName);
        }
        if self.cadences.is_empty() {
            return Err(ConfigError::NoCadences);
        }
        for (index, cadence) in self.cadences.iter().enumerate() {
            if self.cadences[..index].contains(cadence) {
                return Err(ConfigError::DuplicateCadence(*cadence));
            }
        }
        if self.max_pending == 0 {
            return Err(ConfigError::NoRoomForRequests);
        }
        Ok(())
    }
}

pub(crate) struct Board {
    pub(crate) id: BoardId,
    pub(crate) label: String,
    pub(crate) cadence: Cadence,
    pub(crate) latest: Option<Reading>,
    /// The station's signature over `latest`, when the station signs.
    pub(crate) signed: Option<SignedReading>,
}

pub(crate) struct State {
    pub(crate) config: StationConfig,
    signer: Option<Arc<dyn ReadingSigner>>,
    pub(crate) boards: Vec<Board>,
    pub(crate) pending: Vec<Pending>,
    /// Advances when a reading is recorded or the boards change.
    pub(crate) readings_revision: u64,
    /// Advances when a board, a cadence or the waiting requests change. The
    /// boards and requests projections share it.
    pub(crate) control_revision: u64,
    next_request: u64,
}

impl State {
    pub(crate) fn board(&self, id: &BoardId) -> Option<&Board> {
        self.boards.iter().find(|board| board.id == *id)
    }

    /// Records a viewer's request, or says why the station cannot hold it.
    pub(crate) fn ask(&mut self, app: &str, target: usize, every: Cadence) -> Result<(), String> {
        let Some(board) = self.boards.get(target) else {
            return Err("intent target is not a board in this snapshot".into());
        };
        if board.cadence == every {
            return Err(format!(
                "{} is already recorded {}",
                board.label,
                every.label().to_lowercase()
            ));
        }
        if self.pending.len() >= self.config.max_pending {
            return Err("too many requests are already waiting for the owner".into());
        }
        self.next_request += 1;
        self.pending.push(Pending {
            id: RequestId(self.next_request),
            app: app.to_string(),
            board: board.id.clone(),
            every,
            asked_at: self.control_revision,
        });
        self.control_revision += 1;
        Ok(())
    }

    fn take(&mut self, id: RequestId) -> Result<Pending, NotWaiting> {
        let at = self.pending.iter().position(|pending| pending.id == id);
        let request = self.pending.remove(at.ok_or(NotWaiting(id))?);
        self.control_revision += 1;
        Ok(request)
    }
}

/// The station's handle on its route. Clones share one station.
#[derive(Clone)]
pub struct StationRoute {
    state: Arc<Mutex<State>>,
}

impl StationRoute {
    /// A station that records readings unsigned.
    ///
    /// # Errors
    /// When the configuration names no station, offers no cadence or the
    /// same one twice, or leaves no room for a waiting request.
    pub fn new(config: StationConfig) -> Result<Self, ConfigError> {
        Self::build(config, None)
    }

    /// A station that signs each reading it records (station-route D4).
    ///
    /// # Errors
    /// As [`new`](Self::new).
    pub fn signed(
        config: StationConfig,
        signer: Arc<dyn ReadingSigner>,
    ) -> Result<Self, ConfigError> {
        Self::build(config, Some(signer))
    }

    fn build(
        config: StationConfig,
        signer: Option<Arc<dyn ReadingSigner>>,
    ) -> Result<Self, ConfigError> {
        config.check()?;
        Ok(Self {
            state: Arc::new(Mutex::new(State {
                config,
                signer,
                boards: Vec::new(),
                pending: Vec::new(),
                readings_revision: 1,
                control_revision: 1,
                next_request: 0,
            })),
        })
    }

    pub(crate) fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The endpoint one admitted application reads and asks through. `app`
    /// is the name its requests are recorded under.
    pub fn viewer(&self, app: impl Into<String>) -> Viewer {
        Viewer::new(self.clone(), app.into())
    }

    /// Adds a board the station collects from at `cadence`. Returns false,
    /// changing nothing, when a board already has that id.
    pub fn add_board(&self, id: BoardId, label: impl Into<String>, cadence: Cadence) -> bool {
        let mut state = self.lock();
        if state.board(&id).is_some() {
            return false;
        }
        state.boards.push(Board {
            id,
            label: label.into(),
            cadence,
            latest: None,
            signed: None,
        });
        state.readings_revision += 1;
        state.control_revision += 1;
        true
    }

    /// Removes a board, its reading and every request waiting on it.
    pub fn remove_board(&self, id: &BoardId) -> bool {
        let mut state = self.lock();
        let before = state.boards.len();
        state.boards.retain(|board| board.id != *id);
        if state.boards.len() == before {
            return false;
        }
        state.pending.retain(|pending| pending.board != *id);
        state.readings_revision += 1;
        state.control_revision += 1;
        true
    }

    /// Records what a board reported, signing it when the station signs.
    /// This is the only way a reading enters.
    ///
    /// # Errors
    /// When the board is unknown, the reading is no newer than the one held
    /// from the same boot, a measure is not finite, or signing fails.
    pub fn record(&self, reading: Reading) -> Result<(), RecordError> {
        let mut guard = self.lock();
        let state = &mut *guard;
        let Some(board) = state.boards.iter_mut().find(|board| board.id == reading.board) else {
            return Err(RecordError::UnknownBoard(reading.board));
        };
        if let Some(measure) = reading.measures.iter().find(|m| !m.value.is_finite()) {
            return Err(RecordError::NotFinite(measure.name.clone()));
        }
        if let Some(held) = &board.latest
            && held.boot == reading.boot
            && reading.sequence <= held.sequence
        {
            return Err(RecordError::NotNewer {
                held: held.sequence,
                offered: reading.sequence,
            });
        }
        board.signed = match &state.signer {
            Some(signer) => Some(
                SignedReading::seal(&state.config.name, &reading, signer.as_ref())
                    .map_err(RecordError::Unsigned)?,
            ),
            None => None,
        };
        board.latest = Some(reading);
        state.readings_revision += 1;
        Ok(())
    }

    /// How often the station should sample and record this board now.
    pub fn cadence(&self, id: &BoardId) -> Option<Cadence> {
        self.lock().board(id).map(|board| board.cadence)
    }

    /// The reading held for this board.
    pub fn latest(&self, id: &BoardId) -> Option<Reading> {
        self.lock().board(id).and_then(|board| board.latest.clone())
    }

    /// The reading held for this board with the station's signature, when
    /// the station signs.
    pub fn latest_signed(&self, id: &BoardId) -> Option<SignedReading> {
        self.lock().board(id).and_then(|board| board.signed.clone())
    }

    /// The requests waiting for the owner, oldest first.
    pub fn pending(&self) -> Vec<Pending> {
        self.lock().pending.clone()
    }

    /// Makes a waiting request the board's cadence and drops the others
    /// waiting on that board, which were asked against the old one.
    ///
    /// # Errors
    /// When the request is not waiting.
    pub fn approve(&self, id: RequestId) -> Result<Approved, NotWaiting> {
        let mut state = self.lock();
        let request = state.take(id)?;
        if let Some(board) = state.boards.iter_mut().find(|board| board.id == request.board) {
            board.cadence = request.every;
        }
        let (superseded, kept) = std::mem::take(&mut state.pending)
            .into_iter()
            .partition(|pending| pending.board == request.board);
        state.pending = kept;
        Ok(Approved {
            board: request.board,
            every: request.every,
            superseded,
        })
    }

    /// Drops a waiting request. The board's cadence stays as it was.
    ///
    /// # Errors
    /// When the request is not waiting.
    pub fn refuse(&self, id: RequestId) -> Result<Pending, NotWaiting> {
        self.lock().take(id)
    }
}
