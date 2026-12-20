use std::fmt;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use crate::cadence::Cadence;
use crate::seal::{ReadingSigner, SealError, SignedReading};
use crate::viewer::Viewer;

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct BoardId(pub String);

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

#[derive(Clone, Debug, PartialEq)]
pub struct Reading {
    pub board: BoardId,
    pub boot: u64,
    pub sequence: u64,
    pub uptime_ms: u64,
    pub measures: Vec<Measure>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct RequestId(pub u64);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pending {
    pub id: RequestId,
    pub app: String,
    pub board: BoardId,
    pub every: Cadence,
    pub asked_at: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Approved {
    pub board: BoardId,
    pub every: Cadence,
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
    NotNewer { held: u64, offered: u64 },
    NotFinite(String),
    Unsigned(SealError),
}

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

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StationConfig {
    pub name: String,
    pub label: String,
    pub cadences: Vec<Cadence>,
    pub max_pending: usize,
}

impl StationConfig {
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
    pub(crate) signed: Option<SignedReading>,
}

pub(crate) struct State {
    pub(crate) config: StationConfig,
    signer: Option<Arc<dyn ReadingSigner>>,
    pub(crate) boards: Vec<Board>,
    pub(crate) pending: Vec<Pending>,
    pub(crate) readings_revision: u64,
    pub(crate) control_revision: u64,
    next_request: u64,
}

impl State {
    pub(crate) fn board(&self, id: &BoardId) -> Option<&Board> {
        self.boards.iter().find(|board| board.id == *id)
    }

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

#[derive(Clone)]
pub struct StationRoute {
    state: Arc<Mutex<State>>,
}

impl StationRoute {
    pub fn new(config: StationConfig) -> Result<Self, ConfigError> {
        Self::build(config, None)
    }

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

    pub fn viewer(&self, app: impl Into<String>) -> Viewer {
        Viewer::new(self.clone(), app.into())
    }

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

    pub fn cadence(&self, id: &BoardId) -> Option<Cadence> {
        self.lock().board(id).map(|board| board.cadence)
    }

    pub fn latest(&self, id: &BoardId) -> Option<Reading> {
        self.lock().board(id).and_then(|board| board.latest.clone())
    }

    pub fn latest_signed(&self, id: &BoardId) -> Option<SignedReading> {
        self.lock().board(id).and_then(|board| board.signed.clone())
    }

    pub fn pending(&self) -> Vec<Pending> {
        self.lock().pending.clone()
    }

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

    pub fn refuse(&self, id: RequestId) -> Result<Pending, NotWaiting> {
        self.lock().take(id)
    }
}
