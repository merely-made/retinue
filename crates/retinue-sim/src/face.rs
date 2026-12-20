use radio_face::{
    EventKind, EventSource, HostSnapshot, LocalStatus, Personality, RxSummary, Text, TxResult,
    UiEvent,
};
use serde::{Deserialize, Serialize};

use crate::trace::{Event, FaceEventKind, NodeState, Trace};

pub const FACE_SCHEMA: &str = "retinue-sim.face-track/v1";
pub const LOCAL_SCHEMA: &str = "radio-mirror.local/v1";
pub const HOST_SCHEMA: &str = "radio-mirror.host/v1";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Face {
    pub local: LocalStatus,
    pub host: HostSnapshot,
}

pub fn face(state: &NodeState) -> Face {
    let local = LocalStatus {
        tx_frames: state.tx_frames,
        rx_frames: state.rx_frames,
        last_tx: state
            .last_tx_len
            .map_or(TxResult::None, |frame_len| TxResult::Sent { frame_len }),
        last_rx: state.last_rx_len.map(|frame_len| RxSummary {
            frame_len,
            ..RxSummary::default()
        }),
        ..LocalStatus::default()
    };
    let links = u8::try_from(state.links).unwrap_or(u8::MAX);
    let host = HostSnapshot {
        personality: Personality::Retinue,
        link_count: links,
        admitted_links: links,
        event: state.event.as_ref().map(|event| UiEvent {
            source: EventSource::Local,
            kind: event_kind(event.kind),
            text: Text::from_truncated(&event.text),
        }),
        ..HostSnapshot::default()
    };
    Face { local, host }
}

fn event_kind(kind: FaceEventKind) -> EventKind {
    match kind {
        FaceEventKind::Info => EventKind::Info,
        FaceEventKind::Received => EventKind::Received,
        FaceEventKind::Transmitted => EventKind::Transmitted,
        FaceEventKind::Delivered => EventKind::Delivered,
        FaceEventKind::Propagated => EventKind::Propagated,
        FaceEventKind::Failed => EventKind::Failed,
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FaceTrack {
    pub schema: String,
    pub route_trace: String,
    pub trace_sha256: String,
    pub scenario: String,
    pub entries: Vec<FaceEntry>,
}

impl FaceTrack {
    pub fn from_trace(trace: &Trace) -> Self {
        let entries = trace
            .events
            .iter()
            .enumerate()
            .filter_map(|(index, event)| {
                let (t, node, state) = match event {
                    Event::Transmit { t, node, state, .. }
                    | Event::Receive { t, node, state, .. }
                    | Event::LinkRequestExpired { t, node, state, .. } => (*t, node, state),
                    Event::Cut { .. }
                    | Event::Send { .. }
                    | Event::SendRefused { .. }
                    | Event::Delivered { .. } => return None,
                };
                let Face { local, host } = face(state);
                Some(FaceEntry {
                    event: u32::try_from(index).expect("fewer than 2^32 events"),
                    t,
                    node: node.clone(),
                    local: LocalDocument::from(&local),
                    host: HostDocument::from(&host),
                })
            })
            .collect();
        let digest = retinue::hash::full_hash(trace.to_json().as_bytes());
        Self {
            schema: FACE_SCHEMA.to_owned(),
            route_trace: trace.schema.clone(),
            trace_sha256: digest.iter().map(|byte| format!("{byte:02x}")).collect(),
            scenario: trace.scenario.clone(),
            entries,
        }
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string(self).expect("face track types serialize")
    }

    pub fn from_json(json: &str) -> serde_json::Result<Self> {
        serde_json::from_str(json)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FaceEntry {
    pub event: u32,
    pub t: u64,
    pub node: String,
    pub local: LocalDocument,
    pub host: HostDocument,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LocalDocument {
    pub schema: String,
    pub tx_frames: u32,
    pub rx_frames: u32,
    pub last_rx: Option<RxDocument>,
    pub last_tx: TxDocument,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RxDocument {
    pub frame_len: u16,
    pub rssi_dbm: i16,
    pub snr_tenths_db: i16,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub enum TxDocument {
    None,
    Sent { frame_len: u16 },
    Failed { code: u8 },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HostDocument {
    pub schema: String,
    pub valid_for_secs: u16,
    pub personality: String,
    pub link_count: u8,
    pub admitted_links: u8,
    pub queue_depth: u16,
    pub event: Option<EventDocument>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EventDocument {
    pub source: String,
    pub kind: String,
    pub text: String,
}

impl From<&LocalStatus> for LocalDocument {
    fn from(local: &LocalStatus) -> Self {
        Self {
            schema: LOCAL_SCHEMA.to_owned(),
            tx_frames: local.tx_frames,
            rx_frames: local.rx_frames,
            last_rx: local.last_rx.map(|rx| RxDocument {
                frame_len: rx.frame_len,
                rssi_dbm: rx.rssi_dbm,
                snr_tenths_db: rx.snr_tenths_db,
            }),
            last_tx: match local.last_tx {
                TxResult::None => TxDocument::None,
                TxResult::Sent { frame_len } => TxDocument::Sent { frame_len },
                TxResult::Failed { code } => TxDocument::Failed { code },
            },
        }
    }
}

impl From<&HostSnapshot> for HostDocument {
    fn from(host: &HostSnapshot) -> Self {
        Self {
            schema: HOST_SCHEMA.to_owned(),
            valid_for_secs: host.valid_for_secs,
            personality: match host.personality {
                Personality::Phy => "phy",
                Personality::Retinue => "retinue",
                Personality::RNode => "rnode",
                Personality::MeshCore => "meshcore",
                Personality::Sennet => "sennet",
            }
            .to_owned(),
            link_count: host.link_count,
            admitted_links: host.admitted_links,
            queue_depth: host.queue_depth,
            event: host.event.map(|event| EventDocument {
                source: match event.source {
                    EventSource::Local => "local",
                    EventSource::Host => "host",
                }
                .to_owned(),
                kind: match event.kind {
                    EventKind::Info => "info",
                    EventKind::Received => "received",
                    EventKind::Transmitted => "transmitted",
                    EventKind::Delivered => "delivered",
                    EventKind::Propagated => "propagated",
                    EventKind::Failed => "failed",
                }
                .to_owned(),
                text: event.text.as_str().to_owned(),
            }),
        }
    }
}
