use serde::{Deserialize, Serialize};

use crate::scenario::{Cut, Edge, Send, Timing};

pub const SCHEMA: &str = "retinue-sim.route-trace/v1";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Trace {
    pub schema: String,
    pub scenario: String,
    pub profile: Profile,
    pub timing: Timing,
    pub nodes: Vec<NodeInfo>,
    pub edges: Vec<Edge>,
    pub cuts: Vec<Cut>,
    pub sends: Vec<Send>,
    pub events: Vec<Event>,
    pub messages: Vec<Message>,
}

impl Trace {
    pub fn to_json(&self) -> String {
        serde_json::to_string(self).expect("trace types serialize")
    }

    pub fn from_json(json: &str) -> serde_json::Result<Self> {
        serde_json::from_str(json)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Profile {
    pub peers: u32,
    pub actions: u32,
    pub links: u32,
    pub routes: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NodeInfo {
    pub name: String,
    pub destination: String,
    pub identity: String,
    pub transit: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Event {
    Cut { t: u64, a: String, b: String },
    Send {
        t: u64,
        message: u32,
        from: String,
        to: String,
        via: Option<String>,
        hops: Option<u8>,
    },
    SendRefused {
        t: u64,
        message: u32,
        from: String,
        to: String,
        reason: Refusal,
    },
    Transmit {
        t: u64,
        frame: u32,
        node: String,
        origin: Origin,
        cause: Option<u32>,
        packet: PacketSummary,
        heard_by: Vec<String>,
        blocked: Vec<String>,
        state: NodeState,
    },
    Receive {
        t: u64,
        frame: u32,
        node: String,
        effects: Vec<Effect>,
        state: NodeState,
    },
    LinkRequestExpired {
        t: u64,
        node: String,
        link: String,
        message: Option<u32>,
        state: NodeState,
    },
    Delivered {
        t: u64,
        message: u32,
        node: String,
        path: Vec<String>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Refusal {
    UnknownDestination,
    PendingFull,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Origin {
    Announce,
    App,
    Reply,
    Forward,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PacketKind {
    Announce,
    LinkRequest,
    Proof,
    Data,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PacketSummary {
    pub packet_type: PacketKind,
    pub header: u8,
    pub hops: u8,
    pub destination: String,
    pub destination_node: Option<String>,
    pub transport: Option<String>,
    pub context: u8,
    pub len: u16,
    pub hash: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "effect", rename_all = "snake_case")]
pub enum Effect {
    Learned {
        destination: String,
    },
    LinkUp {
        link: String,
    },
    LinkDown {
        link: String,
    },
    Data {
        link: String,
        len: u32,
        message: Option<u32>,
    },
    Resource {
        link: String,
        len: u32,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NodeState {
    pub tx_frames: u32,
    pub rx_frames: u32,
    pub last_tx_len: Option<u16>,
    pub last_rx_len: Option<u16>,
    pub links: u32,
    pub pending_links: u32,
    pub peers: u32,
    pub routes: Vec<RouteState>,
    pub event: Option<FaceEvent>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RouteState {
    pub to: String,
    pub via: Option<String>,
    pub hops: u8,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FaceEvent {
    pub kind: FaceEventKind,
    pub text: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FaceEventKind {
    Info,
    Received,
    Transmitted,
    Delivered,
    Propagated,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Message {
    pub id: u32,
    pub from: String,
    pub to: String,
    pub sent_at: u64,
    pub link: Option<String>,
    pub delivered: Option<Delivery>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Delivery {
    pub t: u64,
    pub path: Vec<String>,
}
