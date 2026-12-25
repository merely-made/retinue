use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::Sender;
use std::time::Instant;

use ostiary::declaration::AppDeclaration;
use postilion::management::ManagementSnapshot;
use station_custody::{DjinnStationAuthority, SIGNALMAN_APP, SitedStationReadingSigner};
use station_route::{
    Approved, BoardId, Cadence, Measure, Offer, Pending, Reading, ReadingSigner, RequestId,
    SealError,
    ServeError, offering,
    StationConfig, StationRoute,
};

use super::{OpenedStation, StationEvent, StationSettings};
use crate::network::LayoutWake;

pub const ROUTE: &str = "signalman-station";
const MAX_VIEWERS: usize = 4;
const CADENCES_FILE: &str = "station-cadences.json";
const DEFAULT_CADENCE_SECS: u32 = 300;

pub fn offered_from_env() -> bool {
    offered(std::env::var("SIGNALMAN_STATION_ROUTE").ok().as_deref())
}

fn offered(switch: Option<&str>) -> bool {
    !switch.is_some_and(|value| value.trim().eq_ignore_ascii_case("off"))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RouteStatus {
    Off,
    NotServed(String),
    Offered,
    Withdrawn,
}

impl RouteStatus {
    pub fn describe(&self) -> String {
        match self {
            Self::Off => "Switched off (SIGNALMAN_STATION_ROUTE=off).".into(),
            Self::NotServed(reason) => format!("Not served: {reason}"),
            Self::Offered => format!("Offered at Djinn as \u{201c}{ROUTE}\u{201d}."),
            Self::Withdrawn => "Djinn withdrew the offer.".into(),
        }
    }
}

pub enum RouteUpdate {
    Mounted(Mounted),
    Status(RouteStatus),
    Changed,
}

#[derive(Clone)]
pub struct Mounted {
    station: StationRoute,
    board: BoardId,
    board_label: String,
    data_root: PathBuf,
}

impl Mounted {
    fn open(
        name: &str,
        signer: Option<Arc<dyn ReadingSigner>>,
        board: BoardId,
        board_label: String,
        data_root: &Path,
    ) -> Result<Self, String> {
        let config = StationConfig::new(name);
        let saved = read_cadences(data_root)?
            .get(&board.0)
            .copied()
            .and_then(Cadence::from_secs)
            .filter(|cadence| config.cadences.contains(cadence));
        let default = Cadence::from_secs(DEFAULT_CADENCE_SECS)
            .filter(|cadence| config.cadences.contains(cadence))
            .or_else(|| config.cadences.first().copied());
        let cadence = saved
            .or(default)
            .ok_or("the station offers no cadence")?;
        let station = match signer {
            Some(signer) => StationRoute::signed(config, signer),
            None => StationRoute::new(config),
        }
        .map_err(|error| format!("the station route could not be set up: {error}"))?;
        station.add_board(board.clone(), board_label.clone(), cadence);
        Ok(Self {
            station,
            board,
            board_label,
            data_root: data_root.to_owned(),
        })
    }

    pub fn local(name: &str, board: &str, data_root: &Path) -> Result<Self, String> {
        Self::open(
            name,
            None,
            BoardId(board.to_owned()),
            format!("Board on {board}"),
            data_root,
        )
    }

    pub fn viewer(&self, app: &str) -> station_route::Viewer {
        self.station.viewer(app)
    }

    pub fn board(&self) -> &BoardId {
        &self.board
    }

    pub fn board_label(&self) -> &str {
        &self.board_label
    }

    pub fn cadence(&self) -> Option<Cadence> {
        self.station.cadence(&self.board)
    }

    pub fn latest(&self) -> Option<Reading> {
        self.station.latest(&self.board)
    }

    pub fn pending(&self) -> Vec<Pending> {
        self.station.pending()
    }

    pub fn approve(&self, id: RequestId) -> Result<Approved, String> {
        let approved = self.station.approve(id).map_err(|error| error.to_string())?;
        save_cadence(&self.data_root, &approved.board, approved.every).map_err(|error| {
            format!(
                "{} is in effect but was not saved: {error}",
                approved.every.label()
            )
        })?;
        Ok(approved)
    }

    pub fn refuse(&self, id: RequestId) -> Result<Pending, String> {
        self.station.refuse(id).map_err(|error| error.to_string())
    }
}

struct ReadingsKey {
    key: SitedStationReadingSigner,
    attestation: Vec<u8>,
}

impl ReadingSigner for ReadingsKey {
    fn key(&self) -> [u8; 32] {
        self.key.public_key()
    }

    fn attestation(&self) -> Vec<u8> {
        self.attestation.clone()
    }

    fn sign(&self, message: &[u8]) -> Result<[u8; 64], SealError> {
        self.key.sign(message).map_err(|error| SealError::Refused(error.to_string()))
    }
}

fn mount(settings: &StationSettings, opened: &OpenedStation) -> Result<Mounted, String> {
    let keys = opened
        .authority
        .readings_keys(opened.device_id)
        .map_err(|error| format!("Djinn did not grant the readings key: {error}"))?;
    let key = SitedStationReadingSigner::derive(Arc::new(keys), opened.device_id)
        .map_err(|error| format!("the readings key could not be derived: {error}"))?;
    let attestation = key
        .attestation()
        .map_err(|error| format!("the readings key has no usable attestation: {error}"))?;
    Mounted::open(
        &settings.name,
        Some(Arc::new(ReadingsKey { key, attestation })),
        BoardId(settings.port.clone()),
        format!("Board on {}", settings.port),
        &settings.data_root,
    )
}

pub(super) fn authority(settings: &StationSettings) -> DjinnStationAuthority {
    let authority = DjinnStationAuthority::default();
    match offer(settings) {
        Ok(offer) => {
            let declared = offering(authority.declared().clone(), &offer.route, &offer.label);
            authority.declaring(declared)
        }
        Err(_) => authority,
    }
}

/// What Signalman asks of Djinn, the same for its station and its messages, so
/// that its owner is asked once.
pub fn declaration(settings: Option<&StationSettings>) -> AppDeclaration {
    declaring(settings).declared().clone()
}

/// Djinn, asked with the same declaration.
pub fn declaring(settings: Option<&StationSettings>) -> DjinnStationAuthority {
    settings.map_or_else(DjinnStationAuthority::default, authority)
}

fn offer(settings: &StationSettings) -> Result<Offer, ServeError> {
    Offer::new(SIGNALMAN_APP, ROUTE, settings.name.clone(), MAX_VIEWERS)
}

pub(super) fn start(
    settings: &StationSettings,
    opened: &OpenedStation,
    boot: u64,
    events: &Sender<StationEvent>,
    wake: &LayoutWake,
) -> Option<Feed> {
    let tell = |update: RouteUpdate| {
        let _ = events.send(StationEvent::Route(update));
        wake();
    };
    if !settings.offer_route {
        tell(RouteUpdate::Status(RouteStatus::Off));
        return None;
    }
    let refused = |reason: String| RouteUpdate::Status(RouteStatus::NotServed(reason));
    let mounted = match mount(settings, opened) {
        Ok(mounted) => mounted,
        Err(reason) => {
            tell(refused(reason));
            return None;
        }
    };
    let offer = match offer(settings) {
        Ok(offer) => offer,
        Err(error) => {
            tell(refused(error.to_string()));
            return None;
        }
    };
    tell(RouteUpdate::Mounted(mounted.clone()));
    tell(RouteUpdate::Status(RouteStatus::Offered));
    let station = mounted.station.clone();
    let declared = opened.authority.declared().clone();
    let (events, wake) = (events.clone(), Arc::clone(wake));
    tokio::spawn(async move {
        let status = match station_route::serve(station, offer, declared).await {
            Ok(()) => RouteStatus::Withdrawn,
            Err(error) => RouteStatus::NotServed(format!("Djinn did not serve the route: {error}")),
        };
        let _ = events.send(StationEvent::Route(RouteUpdate::Status(status)));
        wake();
    });
    Some(Feed::new(mounted, boot, Instant::now()))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Counts {
    interfaces: usize,
    routes: usize,
    links: usize,
    announces: usize,
    queued: usize,
}

impl From<&ManagementSnapshot> for Counts {
    fn from(snapshot: &ManagementSnapshot) -> Self {
        Self {
            interfaces: snapshot.interfaces.len(),
            routes: snapshot.routes.len(),
            links: snapshot.links.len(),
            announces: snapshot.current_announces.len(),
            queued: snapshot.counters.outbound_queue_depth,
        }
    }
}

impl Counts {
    fn measures(self) -> Vec<Measure> {
        let count = |name: &str, value: usize, unit: &str| Measure::new(name, value as f64, unit);
        vec![
            count("Interfaces", self.interfaces, "attached"),
            count("Routes", self.routes, "known"),
            count("Links", self.links, "open"),
            count("Announces", self.announces, "heard"),
            count("Outbound queue", self.queued, "packets"),
        ]
    }
}

pub(super) struct Feed {
    mounted: Mounted,
    boot: u64,
    opened: Instant,
    sequence: u64,
    recorded: Option<Instant>,
    waiting: Vec<RequestId>,
}

impl Feed {
    fn new(mounted: Mounted, boot: u64, opened: Instant) -> Self {
        Self {
            mounted,
            boot,
            opened,
            sequence: 0,
            recorded: None,
            waiting: Vec::new(),
        }
    }

    pub(super) fn tick(&mut self, counts: Counts, now: Instant) -> Result<bool, String> {
        let mut changed = false;
        let cadence = self
            .mounted
            .cadence()
            .ok_or("the station route lost its board")?;
        let due = self
            .recorded
            .is_none_or(|recorded| now.duration_since(recorded) >= cadence.duration());
        if due {
            let uptime = now.duration_since(self.opened).as_millis();
            self.mounted
                .station
                .record(Reading {
                    board: self.mounted.board.clone(),
                    boot: self.boot,
                    sequence: self.sequence + 1,
                    uptime_ms: u64::try_from(uptime).unwrap_or(u64::MAX),
                    measures: counts.measures(),
                })
                .map_err(|error| format!("a station reading was not recorded: {error}"))?;
            self.sequence += 1;
            self.recorded = Some(now);
            changed = true;
        }
        let waiting: Vec<RequestId> = self
            .mounted
            .pending()
            .iter()
            .map(|pending| pending.id)
            .collect();
        if waiting != self.waiting {
            self.waiting = waiting;
            changed = true;
        }
        Ok(changed)
    }
}

fn read_cadences(data_root: &Path) -> Result<BTreeMap<String, u32>, String> {
    match std::fs::read_to_string(data_root.join(CADENCES_FILE)) {
        Ok(text) => serde_json::from_str(&text)
            .map_err(|error| format!("saved station cadences were not readable: {error}")),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(BTreeMap::new()),
        Err(error) => Err(format!(
            "saved station cadences were not readable: {error}"
        )),
    }
}

fn save_cadence(data_root: &Path, board: &BoardId, every: Cadence) -> Result<(), String> {
    let mut cadences = read_cadences(data_root)?;
    cadences.insert(board.0.clone(), every.secs());
    let text = serde_json::to_string_pretty(&cadences).map_err(|error| error.to_string())?;
    std::fs::create_dir_all(data_root).map_err(|error| error.to_string())?;
    std::fs::write(data_root.join(CADENCES_FILE), text).map_err(|error| error.to_string())
}

#[cfg(test)]
#[path = "route_tests.rs"]
pub(crate) mod tests;
