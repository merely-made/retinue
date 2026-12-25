use std::collections::BTreeMap;
use std::fmt;
use std::str::FromStr;

use mere_records::changes::{Fault, Look};
use mere_records::keyed::Records;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use signalman_messages::voice::{VoiceClip, VoiceClipFacts};
use signalman_messages::{
    Message, MessageBook, MessageDirection, MessageId, MessagePeer, MessageRecord, MessageStatus,
    MessageTransport, QueuedReason, TextMessage, VoiceMessage,
};

use crate::account::key as account_key;
use crate::{Account, AccountId, parse, value};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Deserialize, Serialize)]
#[serde(transparent)]
pub struct ClipId(#[serde(with = "hex::serde")] [u8; 32]);

impl ClipId {
    pub fn of(clip: &[u8]) -> Self {
        Self(Sha256::digest(clip).into())
    }
}

impl fmt::Display for ClipId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&hex::encode(self.0))
    }
}

impl FromStr for ClipId {
    type Err = String;

    fn from_str(text: &str) -> Result<Self, String> {
        array(text).map(Self)
    }
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Kept {
    outgoing: bool,
    #[serde(with = "hex::serde")]
    peer: [u8; 16],
    peer_key: Option<String>,
    authored_unix_ms: u64,
    seen_unix_ms: u64,
    content: Content,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
enum Content {
    Text { title: String, text: String },
    Voice { clip: ClipId, facts: VoiceClipFacts },
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Standing {
    at_unix_ms: u64,
    state: State,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
enum State {
    Queued(QueuedReason),
    Handed(Carried),
    Accepted,
    Fetched(Carried),
    Received(Carried),
    Cancelled,
    Failed(String),
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Carried {
    #[serde(with = "hex::serde")]
    id: [u8; 32],
    mode: MessageTransport,
}

/// A voice message also needs its clip's bytes stored and named with
/// [`put_voice`] before the records are whole: one of these for each message,
/// so that a clip goes when its message does.
pub fn put_message(records: &mut Records, message: &MessageRecord) -> Result<AccountId, String> {
    let outgoing = message.direction == MessageDirection::Outgoing;
    let (sender, recipient) = (message.message.sender(), message.message.recipient());
    let (local, peer) = if outgoing {
        (sender, recipient)
    } else {
        (recipient, sender)
    };
    let account = AccountId(local.destination);
    let (authored_unix_ms, content) = match &message.message {
        Message::Text(text) => (
            text.authored_unix_ms,
            Content::Text {
                title: text.title.clone(),
                text: text.text.clone(),
            },
        ),
        Message::Voice(voice) => {
            voice.clip.validate().map_err(|error| error.to_string())?;
            let content = Content::Voice {
                clip: ClipId::of(voice.clip.encoded()),
                facts: voice.clip.facts(),
            };
            (voice.authored_unix_ms, content)
        }
    };
    let kept = Kept {
        outgoing,
        peer: peer.destination,
        peer_key: peer.identity.map(hex::encode),
        authored_unix_ms,
        seen_unix_ms: message.first_seen_unix_ms,
        content,
    };
    let id = message.message.id();
    records.0.insert(key("message", account, id), value(&kept)?);
    put_status(
        records,
        account,
        id,
        &message.status,
        message.observed_unix_ms,
    )?;
    Ok(account)
}

pub fn holds(records: &Records, account: AccountId, id: MessageId) -> bool {
    records.0.contains_key(&key("message", account, id))
}

/// Every clip the messages name, and where its bytes are kept.
pub fn voices(records: &Records) -> Result<BTreeMap<ClipId, Value>, String> {
    let mut voices = BTreeMap::new();
    for (rest, reference) in records.of("voice") {
        let kept: Kept = records.get(&format!("message/{rest}"))?;
        if let Content::Voice { clip, .. } = kept.content {
            voices.insert(clip, reference.clone());
        }
    }
    Ok(voices)
}

pub fn put_status(
    records: &mut Records,
    account: AccountId,
    id: MessageId,
    status: &MessageStatus,
    at_unix_ms: u64,
) -> Result<(), String> {
    let standing = Standing {
        at_unix_ms,
        state: status.into(),
    };
    records
        .0
        .insert(key("status", account, id), value(&standing)?);
    Ok(())
}

pub fn put_voice(records: &mut Records, account: AccountId, id: MessageId, reference: Value) {
    records.0.insert(key("voice", account, id), reference);
}

/// Checks a message with its status and voice clip, which stay or go together.
pub(crate) fn check(rest: &str, look: &Look<'_>) -> Result<(), Fault> {
    let [at, status, voice] = ["message", "status", "voice"].map(|kind| format!("{kind}/{rest}"));
    let (account, id) = named(&at)?;
    let local = account_key(account);
    let held = look.each([&at, &status, &voice, &local])?;
    let [message, status_body, voice_body, local] = held;
    let Some(message) = message else {
        return match (status_body, voice_body) {
            (None, None) => Ok(()),
            _ => Err(format!("{at} is gone and its status or voice clip is not").into()),
        };
    };
    let local = local.ok_or_else(|| format!("{at} belongs to an unknown account"))?;
    let status_body = status_body.ok_or_else(|| format!("{status} is missing"))?;
    let kept: Kept = parse(&at, message)?;
    let spoken = matches!(kept.content, Content::Voice { .. });
    if spoken != voice_body.is_some_and(|reference| !reference.is_null()) {
        return Err(format!("{at} and {voice} differ on whether there is a clip").into());
    }
    let standing: Standing = parse(&status, status_body)?;
    let station = Account::named_station(local["station"].as_str().unwrap_or_default())?;
    let record = record(&at, id, station, kept, standing, |_| None)?;
    MessageBook::restore([record]).map_err(|error| format!("{at}: {error}"))?;
    Ok(())
}

pub(crate) fn read(
    records: &Records,
    at: &str,
    accounts: &BTreeMap<AccountId, Account>,
    clip: impl Fn(&ClipId) -> Option<Vec<u8>>,
) -> Result<MessageRecord, String> {
    let (account, id) = named(at)?;
    let local = accounts
        .get(&account)
        .ok_or_else(|| format!("{at} belongs to an unknown account"))?
        .peer();
    let kept: Kept = records.get(at)?;
    let standing: Standing = records.get(&key("status", account, id))?;
    record(at, id, local, kept, standing, clip)
}

fn record(
    at: &str,
    id: MessageId,
    local: MessagePeer,
    kept: Kept,
    standing: Standing,
    clip: impl Fn(&ClipId) -> Option<Vec<u8>>,
) -> Result<MessageRecord, String> {
    let peer = MessagePeer::new(kept.peer, kept.peer_key.as_deref().map(array).transpose()?);
    let (sender, recipient, direction) = if kept.outgoing {
        (local, peer, MessageDirection::Outgoing)
    } else {
        (peer, local, MessageDirection::Incoming)
    };
    let authored = kept.authored_unix_ms;
    let message = match kept.content {
        Content::Text { title, text } => {
            TextMessage::kept(id, sender, recipient, authored, title, text).into()
        }
        Content::Voice { clip: named, facts } => {
            let clip = match clip(&named) {
                Some(bytes) => fetched(at, &named, facts, bytes)?,
                None => VoiceClip::awaiting(facts),
            };
            VoiceMessage::kept(id, sender, recipient, authored, clip).into()
        }
    };
    Ok(MessageRecord {
        message,
        direction,
        status: standing.state.into(),
        observed_unix_ms: standing.at_unix_ms,
        first_seen_unix_ms: kept.seen_unix_ms,
    })
}

fn fetched(
    at: &str,
    named: &ClipId,
    facts: VoiceClipFacts,
    bytes: Vec<u8>,
) -> Result<VoiceClip, String> {
    if ClipId::of(&bytes) != *named {
        return Err(format!("{at} names another clip"));
    }
    let clip = VoiceClip::from_encoded(bytes).map_err(|error| format!("{at}: {error}"))?;
    if clip.facts() == facts {
        Ok(clip)
    } else {
        Err(format!("{at} misdescribes its clip"))
    }
}

pub(crate) fn reach(status: &Value) -> Option<u64> {
    let standing: Standing = serde_json::from_value(status.clone()).ok()?;
    Some(match standing.state {
        State::Queued(_) => 0,
        State::Cancelled | State::Failed(_) => 1,
        State::Handed(_) => 2,
        State::Accepted => 3,
        State::Fetched(_) => 4,
        State::Received(_) => 5,
    })
}

pub(crate) fn earliness(message: &Value) -> Option<u64> {
    message["seen_unix_ms"].as_u64().map(|seen| u64::MAX - seen)
}

fn key(kind: &str, account: AccountId, id: MessageId) -> String {
    format!("{kind}/{account}/{}", hex::encode(id.0))
}

fn named(at: &str) -> Result<(AccountId, MessageId), String> {
    let mut parts = at.split('/').skip(1);
    let (Some(account), Some(id), None) = (parts.next(), parts.next(), parts.next()) else {
        return Err(format!("{at} names no message"));
    };
    let (account, id) = (AccountId(array(account)?), MessageId(array(id)?));
    if at == key("message", account, id) {
        Ok((account, id))
    } else {
        Err(format!("{at} names no message"))
    }
}

fn array<const N: usize>(text: &str) -> Result<[u8; N], String> {
    let mut bytes = [0; N];
    hex::decode_to_slice(text, &mut bytes).map_err(|error| format!("{text}: {error}"))?;
    if hex::encode(bytes) == text {
        Ok(bytes)
    } else {
        Err(format!("{text} is not lower-case"))
    }
}

impl From<&MessageStatus> for State {
    fn from(status: &MessageStatus) -> Self {
        let carried = |id: &[u8; 32], mode: &MessageTransport| Carried {
            id: *id,
            mode: *mode,
        };
        match status {
            MessageStatus::Queued(reason) => Self::Queued(reason.clone()),
            MessageStatus::HandedToRadio { transport_id, mode } => {
                Self::Handed(carried(transport_id, mode))
            }
            MessageStatus::AcceptedByPropagationNode => Self::Accepted,
            MessageStatus::FetchedFromPropagationNode { transport_id, mode } => {
                Self::Fetched(carried(transport_id, mode))
            }
            MessageStatus::ReceivedDirect { transport_id, mode } => {
                Self::Received(carried(transport_id, mode))
            }
            MessageStatus::Cancelled => Self::Cancelled,
            MessageStatus::Failed(reason) => Self::Failed(reason.clone()),
        }
    }
}

impl From<State> for MessageStatus {
    fn from(state: State) -> Self {
        match state {
            State::Queued(reason) => Self::Queued(reason),
            State::Handed(Carried { id, mode }) => Self::HandedToRadio {
                transport_id: id,
                mode,
            },
            State::Accepted => Self::AcceptedByPropagationNode,
            State::Fetched(Carried { id, mode }) => Self::FetchedFromPropagationNode {
                transport_id: id,
                mode,
            },
            State::Received(Carried { id, mode }) => Self::ReceivedDirect {
                transport_id: id,
                mode,
            },
            State::Cancelled => Self::Cancelled,
            State::Failed(reason) => Self::Failed(reason),
        }
    }
}
