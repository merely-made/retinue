//! Stock radios whose conversations follow their person to every device. A
//! radio's journal on this device stays the owner of what it sends.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use conversation_records::{EVERYONE, RadioAccount, RadioAddress, RadioReach, RadioText, text_id};
use signalman::comms_adapter::comms::{DeliveryStatus, Direction, ProtocolKind};
use signalman::radio_comms::{CompanionScope, RadioComms, RadioRecord};

use crate::messages::Ask;

/// Asks Djinn for the person's word that a radio is theirs.
pub type Claims = Box<dyn FnMut(&RadioAddress) -> Result<RadioAccount, String> + Send>;
pub type Texts = BTreeMap<String, RadioText>;

#[derive(Clone, Default)]
pub struct Radios {
    inner: Arc<Mutex<Held>>,
}

#[derive(Default)]
struct Held {
    here: Vec<(RadioAddress, RadioComms)>,
    asked: BTreeSet<RadioAddress>,
    /// Nothing until the shared conversations are open.
    shared: Option<Arc<BTreeMap<RadioAddress, Texts>>>,
    trouble: Option<String>,
    asks: Option<Sender<Ask>>,
}

/// Where a radio's conversations are kept.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Keeping {
    /// Djinn is not open, so it is not known.
    Closed,
    Here,
    Asked,
    Everywhere,
}

impl Radios {
    fn held(&self) -> MutexGuard<'_, Held> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Follows the journal of a radio this device is or was connected to.
    pub fn attach(&self, journal: &RadioComms) {
        let Ok(address) = journal.scope().map(|scope| address(&scope)) else {
            return;
        };
        let mut held = self.held();
        held.here.retain(|(known, _)| *known != address);
        held.here.push((address, journal.clone()));
        held.nudge();
    }

    pub fn confirm(&self, radio: RadioAddress) {
        let mut held = self.held();
        held.asked.insert(radio);
        held.trouble = None;
        held.nudge();
    }

    pub fn keeping(&self, radio: &RadioAddress) -> Keeping {
        let held = self.held();
        match &held.shared {
            None => Keeping::Closed,
            Some(shared) if shared.contains_key(radio) => Keeping::Everywhere,
            Some(_) if held.asked.contains(radio) => Keeping::Asked,
            Some(_) => Keeping::Here,
        }
    }

    pub fn trouble(&self) -> Option<String> {
        self.held().trouble.clone()
    }

    /// What the person's other devices know from radios of this kind and
    /// `journal` does not hold, the newest first.
    pub fn elsewhere(
        &self,
        kind: ProtocolKind,
        journal: Option<&RadioComms>,
    ) -> Vec<(RadioAddress, Vec<RadioText>)> {
        let shared = self.held().shared.clone().unwrap_or_default();
        let here = journal.and_then(|journal| {
            let scope = journal.scope().ok()?;
            Some((address(&scope), texts(journal).ok()?))
        });
        let of_kind = |radio: &&RadioAddress| kind_of(radio) == kind;
        let mut elsewhere = Vec::new();
        for radio in shared.keys().filter(of_kind) {
            let known = here.as_ref().filter(|(address, _)| address == radio);
            let known = known.map(|(_, texts)| texts);
            let mut texts: Vec<_> = shared[radio]
                .iter()
                .filter(|(id, _)| known.is_none_or(|known| !known.contains_key(*id)))
                .map(|(_, text)| text.clone())
                .collect();
            texts.sort_by_key(|text| std::cmp::Reverse(text.at_unix_ms));
            if !texts.is_empty() {
                elsewhere.push((*radio, texts));
            }
        }
        elsewhere
    }

    pub(crate) fn follow(&self, asks: Sender<Ask>) {
        self.held().asks = Some(asks);
    }

    pub(crate) fn show(&self, shared: Option<BTreeMap<RadioAddress, Texts>>) {
        let mut held = self.held();
        if let Some(shared) = &shared {
            held.asked.retain(|radio| !shared.contains_key(radio));
        }
        held.shared = shared.map(Arc::new);
    }

    pub(crate) fn asked(&self) -> Vec<RadioAddress> {
        self.held().asked.iter().copied().collect()
    }

    pub(crate) fn answered(&self, radio: &RadioAddress) {
        self.held().asked.remove(radio);
    }

    /// Returns whether what is shown changed.
    pub(crate) fn stand(&self, trouble: Option<String>) -> bool {
        let mut held = self.held();
        let changed = held.trouble != trouble;
        held.trouble = trouble;
        changed
    }

    /// Up to `most` texts that confirmed radios have here and the shared
    /// conversations lack, or have at an earlier stage.
    pub(crate) fn unshared(&self, most: usize) -> Vec<(RadioAddress, String, RadioText)> {
        let (here, shared) = {
            let held = self.held();
            (held.here.clone(), held.shared.clone().unwrap_or_default())
        };
        let mut unshared = Vec::new();
        for (radio, journal) in &here {
            let (Some(known), Ok(texts)) = (shared.get(radio), texts(journal)) else {
                continue;
            };
            let new = texts
                .into_iter()
                .filter(|(id, text)| known.get(id) != Some(text) && text.check(radio).is_ok());
            unshared.extend(new.map(|(id, text)| (*radio, id, text)));
        }
        unshared.truncate(most);
        unshared
    }
}

impl Held {
    fn nudge(&self) {
        if let Some(asks) = &self.asks {
            let _ = asks.send(Ask::Look);
        }
    }
}

pub fn address(scope: &CompanionScope) -> RadioAddress {
    match scope {
        CompanionScope::Meshtastic { node, .. } => RadioAddress::Meshtastic(*node),
        CompanionScope::MeshCore { key, .. } => RadioAddress::MeshCore(*key),
    }
}

/// How a person knows the radio, without its kind.
pub fn name(radio: &RadioAddress) -> String {
    let name = radio.to_string();
    name.rsplit('/').next().unwrap_or_default().to_owned()
}

fn kind_of(radio: &RadioAddress) -> ProtocolKind {
    match radio {
        RadioAddress::Meshtastic(_) => ProtocolKind::Meshtastic,
        RadioAddress::MeshCore(_) => ProtocolKind::MeshCore,
    }
}

fn texts(journal: &RadioComms) -> Result<Texts, String> {
    let told = |error: signalman::comms_adapter::comms::AdapterError| error.to_string();
    let scope = journal.scope().map_err(told)?;
    let records = journal.records().map_err(told)?;
    let texts = records.iter().map(|record| text(&scope, record));
    Ok(texts.map(|text| (text_id(&text), text)).collect())
}

fn text(scope: &CompanionScope, record: &RadioRecord) -> RadioText {
    let (realm, channel) = match scope {
        CompanionScope::Meshtastic { realm, channel, .. } => (realm, Some(*channel)),
        CompanionScope::MeshCore { realm, .. } => (realm, None),
    };
    let message = &record.message;
    let incoming = message.direction == Direction::Incoming;
    let peer = record.conversation.key.rsplit('/').next();
    RadioText {
        realm: realm.clone(),
        channel,
        peer: peer.unwrap_or_default().to_owned(),
        author: incoming.then(|| message.author.address.clone()),
        id: message.id.0.clone(),
        at_unix_ms: message.timestamp_ms,
        text: message.body.text().to_owned(),
        reach: reach(&record.delivery),
    }
}

fn reach(delivery: &DeliveryStatus) -> RadioReach {
    match delivery {
        DeliveryStatus::Queued(_) => RadioReach::Queued,
        DeliveryStatus::HandedToRadio => RadioReach::Handed,
        DeliveryStatus::ProtocolAcknowledged => RadioReach::Acknowledged,
        DeliveryStatus::ReceivedByRadio | DeliveryStatus::ReceivedDirect => RadioReach::Received,
        DeliveryStatus::Cancelled => RadioReach::Failed("cancelled".into()),
        DeliveryStatus::Failed { detail } => RadioReach::Failed(detail.clone()),
        DeliveryStatus::Unknown
        | DeliveryStatus::AcceptedByPropagationNode
        | DeliveryStatus::FetchedFromPropagationNode => RadioReach::Unknown,
    }
}

/// One line for a text from another device.
pub fn line(text: &RadioText) -> String {
    let to = match text.peer.as_str() {
        EVERYONE => "everyone",
        peer => peer,
    };
    let who = match &text.author {
        Some(author) if text.peer == EVERYONE => format!("From {author} to everyone"),
        Some(author) => format!("From {author}"),
        None => format!("To {to}"),
    };
    let reach = match &text.reach {
        RadioReach::Queued => "Waiting for the device that has the radio",
        RadioReach::Unknown => "Delivery unknown",
        RadioReach::Failed(_) => "Failed",
        RadioReach::Handed => "Handed to the radio",
        RadioReach::Acknowledged => "Acknowledged",
        RadioReach::Received => "Received",
    };
    format!("{who}: {}. {reach}", text.text)
}
