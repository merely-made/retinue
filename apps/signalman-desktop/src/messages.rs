use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex, MutexGuard};

use conversation_records::{Account, AccountId, Correspondence};
use domain_store::Side;
use gaz::{Contact, ContactBook, Endpoint, EndpointKind, PersonaScope, TypedKey};
use muniment::{Backend, Journal, JsonSlots, MemoryBackend, RedbBackend, StoreError};
use personae::PersonaId;
use serde::{Deserialize, Serialize};
use signalman::message::{
    ApplyOutcome, MessageBook, MessageDirection, MessageEvent, MessageId, MessagePeer,
    MessageRecord, QueuedReason, TextMessage,
};

use crate::radios::Radios;

const UNSHARED_SLOT: &str = "signalman/conversations/v1/unshared";
const STATION_SLOT: &str = "signalman/conversations/v1/station";
const MARK_SLOT: &str = "signalman/conversations/v1/mark";

type DynBackend = Box<dyn Backend + Send + Sync>;

#[derive(Clone, Debug, Deserialize, Serialize)]
enum Entry {
    Message(MessageEvent),
    Contact {
        met_by: Option<MessagePeer>,
        contact: Contact,
        edited_unix_ms: u64,
    },
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
struct StationRecord {
    local: Option<MessagePeer>,
    accounts: Vec<Account>,
}

pub(crate) enum Ask {
    Look,
    Reopen,
    Choose(Side),
    Stop,
}

/// Why some messages are on this device only, or what another device changed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Standing {
    pub closed: Option<String>,
    pub trouble: Option<String>,
    pub unclaimed: Option<String>,
    pub difference: Option<String>,
}

/// How much goes to Djinn in one save. It takes a larger one in parts, but only
/// where the records are whole at each cut, which a long run of messages isn't.
pub(crate) const TOGETHER: usize = 100;
const TEXT_TOGETHER: usize = 64 * 1024;

/// What this device has that its person's shared conversations lack, up to one
/// save's worth.
#[derive(Default)]
pub(crate) struct Unshared {
    pub accounts: BTreeMap<AccountId, Account>,
    pub messages: Vec<(AccountId, MessageRecord)>,
    pub contacts: Vec<(Contact, u64)>,
    pub more: bool,
    at: BTreeSet<usize>,
}

impl Unshared {
    pub fn is_empty(&self) -> bool {
        self.at.is_empty()
    }
}

/// Messages and contacts as shown. Each change is kept on this device first and
/// leaves it once the shared conversations hold it.
#[derive(Clone)]
pub struct MessageStore {
    inner: Arc<Mutex<Held>>,
    pub radios: Radios,
}

impl MessageStore {
    pub fn memory(scope: impl Into<String>) -> Self {
        let held = Held::from_backend(Box::new(MemoryBackend::new()), scope)
            .expect("a fresh memory message store loads");
        Self::of(held)
    }

    pub fn open(
        path: impl AsRef<Path>,
        scope: impl Into<String>,
    ) -> Result<Self, MessageStoreError> {
        let path = path.as_ref();
        if let Some(parent) = path
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
        {
            std::fs::create_dir_all(parent)?;
        }
        Held::from_backend(Box::new(RedbBackend::open(path)?), scope).map(Self::of)
    }

    fn of(held: Held) -> Self {
        Self {
            inner: Arc::new(Mutex::new(held)),
            radios: Radios::default(),
        }
    }

    fn lock(&self) -> Result<MutexGuard<'_, Held>, MessageStoreError> {
        self.inner
            .lock()
            .map_err(|_| MessageStoreError::Unavailable)
    }

    fn held(&self) -> MutexGuard<'_, Held> {
        self.lock().expect("message journal owner poisoned")
    }

    pub fn append(&self, event: MessageEvent) -> Result<ApplyOutcome, MessageStoreError> {
        self.lock()?.append(event)
    }

    pub fn records(&self) -> std::vec::IntoIter<MessageRecord> {
        let records: Vec<_> = self.book().iter().cloned().collect();
        records.into_iter()
    }

    pub fn book(&self) -> Arc<MessageBook> {
        self.try_book().expect("message journal owner poisoned")
    }

    pub(crate) fn try_book(&self) -> Result<Arc<MessageBook>, MessageStoreError> {
        Ok(self.lock()?.book.clone())
    }

    /// The station this device last ran, which is the one it writes messages for.
    pub fn known_local_peer(&self) -> Option<MessagePeer> {
        self.held().station.local
    }

    pub fn len(&self) -> usize {
        self.held().book.len()
    }

    pub fn is_empty(&self) -> bool {
        self.held().book.is_empty()
    }

    /// How many changes only this device holds.
    pub fn log_len(&self) -> usize {
        self.held().log.len()
    }

    pub fn contacts(&self) -> ContactBook {
        self.held().contacts.clone()
    }

    pub fn contact_name(&self, peer: MessagePeer) -> Option<String> {
        let key = TypedKey::ed25519(peer.identity?);
        let held = self.held();
        let contact = held.contacts.by_key(&key).next()?;
        Some(contact.petname.clone())
    }

    pub fn save_contact(
        &self,
        peer: MessagePeer,
        petname: impl Into<String>,
        now_ms: u64,
    ) -> Result<(), MessageStoreError> {
        self.lock()?.save_contact(peer, petname, now_ms)
    }

    pub(crate) fn queue_text_at(
        &self,
        local: MessagePeer,
        peer: MessagePeer,
        title: &str,
        text: &str,
        now_ms: u64,
    ) -> Result<MessageId, MessageStoreError> {
        let mut held = self.lock()?;
        let mut authored = now_ms;
        let message = loop {
            let message = TextMessage::compose_titled(local, peer, authored, title, text)?;
            if held.book.get(message.id).is_none() {
                break message;
            }
            authored = authored.saturating_add(1);
        };
        let id = message.id;
        held.append(MessageEvent::OutgoingQueued {
            message: message.into(),
            reason: QueuedReason::Offline,
            observed_unix_ms: now_ms,
        })?;
        Ok(id)
    }

    /// Records the station this device runs, and its proof when there is one.
    pub fn link(
        &self,
        local: MessagePeer,
        account: Result<Account, String>,
    ) -> Result<(), MessageStoreError> {
        let mut held = self.lock()?;
        let mut station = held.station.clone();
        station.local = Some(local);
        held.standing.unclaimed = None;
        match account {
            Ok(account) => {
                station.accounts.retain(|known| known.id() != account.id());
                station.accounts.push(account);
            }
            Err(reason) => held.standing.unclaimed = Some(reason),
        }
        pollster::block_on(held.slots.save(STATION_SLOT, &station))?;
        held.station = station;
        held.nudge();
        Ok(())
    }

    pub fn standing(&self) -> Standing {
        self.held().standing.clone()
    }

    pub fn reopen(&self) {
        self.ask(Ask::Reopen);
    }

    pub fn choose(&self, side: Side) {
        self.ask(Ask::Choose(side));
    }

    fn ask(&self, ask: Ask) {
        if let Some(asks) = &self.held().asks {
            let _ = asks.send(ask);
        }
    }

    pub fn take_changed(&self) -> bool {
        std::mem::take(&mut self.held().changed)
    }
}

impl MessageStore {
    pub(crate) fn follow(&self, asks: Sender<Ask>) {
        self.radios.follow(asks.clone());
        self.held().asks = Some(asks);
    }

    /// Returns whether what is shown about the store changed.
    pub(crate) fn stand(&self, change: impl FnOnce(&mut Standing)) -> bool {
        let mut held = self.held();
        let before = held.standing.clone();
        change(&mut held.standing);
        let changed = held.standing != before;
        held.changed |= changed;
        changed
    }

    pub(crate) fn show(&self, persona: &str, shared: Correspondence) {
        let mut held = self.held();
        held.persona = Some(persona.into());
        (held.shared_book, held.shared_contacts) = (Arc::new(shared.book), shared.contacts);
        held.arrange();
        held.changed = true;
        drop(held);
        self.radios.show(Some(shared.radios));
    }

    pub(crate) fn unshared(&self) -> Unshared {
        self.held().unshared()
    }

    pub(crate) fn shared(&self, sent: &Unshared) -> Result<(), MessageStoreError> {
        let mut held = self.lock()?;
        let mut rest = Journal::default();
        for (_, entry) in held
            .log
            .entries()
            .iter()
            .enumerate()
            .filter(|(at, _)| !sent.at.contains(at))
        {
            rest.append(entry.clone());
        }
        pollster::block_on(rest.save(&held.slots, UNSHARED_SLOT))?;
        held.log = rest;
        Ok(())
    }

    pub(crate) fn mark(&self, persona: &str) -> Result<Option<String>, MessageStoreError> {
        let held = self.lock()?;
        let mark = pollster::block_on(held.slots.load(&format!("{MARK_SLOT}/{persona}")))?;
        Ok(mark)
    }

    pub(crate) fn keep_mark(&self, persona: &str, mark: &str) -> Result<(), MessageStoreError> {
        let held = self.lock()?;
        pollster::block_on(held.slots.save(&format!("{MARK_SLOT}/{persona}"), &mark))?;
        Ok(())
    }
}

struct Held {
    slots: JsonSlots<DynBackend>,
    log: Journal<Entry>,
    station: StationRecord,
    persona: Option<String>,
    shared_book: Arc<MessageBook>,
    shared_contacts: ContactBook,
    book: Arc<MessageBook>,
    contacts: ContactBook,
    standing: Standing,
    changed: bool,
    asks: Option<Sender<Ask>>,
}

impl Held {
    fn from_backend(
        backend: DynBackend,
        scope: impl Into<String>,
    ) -> Result<Self, MessageStoreError> {
        let slots = JsonSlots::new(backend);
        let (log, station) = pollster::block_on(async {
            let log = Journal::<Entry>::load(&slots, UNSHARED_SLOT).await?;
            let station = slots.load::<StationRecord>(STATION_SLOT).await?;
            Ok::<_, StoreError>((log, station.unwrap_or_default()))
        })?;
        let contacts = ContactBook::new(PersonaScope::new(scope));
        let mut held = Self {
            slots,
            log,
            station,
            persona: None,
            shared_book: Arc::default(),
            shared_contacts: contacts.clone(),
            book: Arc::default(),
            contacts,
            standing: Standing::default(),
            changed: false,
            asks: None,
        };
        held.arrange();
        Ok(held)
    }

    fn arrange(&mut self) {
        let mut book = (*self.shared_book).clone();
        let mut contacts = self.shared_contacts.clone();
        for entry in self.log.entries() {
            if self.is_another_persons(entry) {
                continue;
            }
            match entry {
                Entry::Message(event) => {
                    let _ = book.apply(event);
                }
                Entry::Contact { contact, .. } => {
                    contacts.insert(contact.clone());
                }
            }
        }
        (self.book, self.contacts) = (Arc::new(book), contacts);
    }

    fn is_another_persons(&self, entry: &Entry) -> bool {
        let local = match entry {
            Entry::Message(event) => local_of(event),
            Entry::Contact { met_by, .. } => *met_by,
        };
        let Some((persona, local)) = self.persona.as_ref().zip(local) else {
            return false;
        };
        self.account(local)
            .is_some_and(|account| persona_of(account.owner()) != *persona)
    }

    fn account(&self, local: MessagePeer) -> Option<&Account> {
        let id = AccountId(local.destination);
        self.station
            .accounts
            .iter()
            .find(|account| account.id() == id)
    }

    fn unshared(&self) -> Unshared {
        let mut unshared = Unshared::default();
        let mut taken = BTreeSet::new();
        let mut text = 0;
        for (at, entry) in self.log.entries().iter().enumerate() {
            let record = match entry {
                Entry::Message(event) => self.book.get(event.message_id()),
                Entry::Contact { .. } => None,
            };
            let local = match entry {
                Entry::Message(_) => record.map(local),
                Entry::Contact { met_by, .. } => *met_by,
            };
            let account = local.and_then(|local| self.account(local));
            let account =
                account.filter(|account| self.persona == Some(persona_of(account.owner())));
            match (entry, record, account) {
                (Entry::Message(_), Some(record), Some(account)) => {
                    if !taken.contains(&record.message.id()) {
                        text += record.message.text().map_or(0, str::len);
                        let some = taken.len() + unshared.contacts.len();
                        if some == TOGETHER || (some > 0 && text > TEXT_TOGETHER) {
                            unshared.more = true;
                            break;
                        }
                        taken.insert(record.message.id());
                        unshared.messages.push((account.id(), record.clone()));
                    }
                }
                (
                    Entry::Contact {
                        met_by,
                        contact,
                        edited_unix_ms,
                    },
                    _,
                    account,
                ) if met_by.is_none() || account.is_some() => {
                    if taken.len() + unshared.contacts.len() == TOGETHER {
                        unshared.more = true;
                        break;
                    }
                    unshared.contacts.push((contact.clone(), *edited_unix_ms));
                }
                _ => continue,
            }
            if let Some(account) = account {
                unshared.accounts.insert(account.id(), account.clone());
            }
            unshared.at.insert(at);
        }
        unshared
    }

    fn append(&mut self, event: MessageEvent) -> Result<ApplyOutcome, MessageStoreError> {
        let mut book = self.book.clone();
        let outcome = Arc::make_mut(&mut book).apply(&event)?;
        if outcome == ApplyOutcome::Duplicate {
            return Ok(outcome);
        }
        self.keep(Entry::Message(event))?;
        self.book = book;
        Ok(outcome)
    }

    fn keep(&mut self, entry: Entry) -> Result<(), MessageStoreError> {
        let mut log = self.log.clone();
        log.append(entry);
        pollster::block_on(log.save(&self.slots, UNSHARED_SLOT))?;
        self.log = log;
        self.nudge();
        Ok(())
    }

    fn nudge(&self) {
        if let Some(asks) = &self.asks {
            let _ = asks.send(Ask::Look);
        }
    }

    fn save_contact(
        &mut self,
        peer: MessagePeer,
        petname: impl Into<String>,
        now_ms: u64,
    ) -> Result<(), MessageStoreError> {
        let identity = peer.identity.ok_or(MessageStoreError::UnprovenContact)?;
        let key = TypedKey::ed25519(identity);
        let mut contact = self
            .contacts
            .by_key(&key)
            .next()
            .cloned()
            .unwrap_or_else(|| {
                Contact::new(petname, key).with_endpoint(Endpoint::new(
                    EndpointKind::Other("reticulum".into()),
                    hex::encode(peer.destination),
                ))
            });
        contact.mark_contacted(now_ms);
        self.keep(Entry::Contact {
            met_by: self.station.local,
            contact: contact.clone(),
            edited_unix_ms: now_ms,
        })?;
        self.contacts.insert(contact);
        Ok(())
    }
}

fn local(record: &MessageRecord) -> MessagePeer {
    match record.direction {
        MessageDirection::Outgoing => record.message.sender(),
        MessageDirection::Incoming => record.message.recipient(),
    }
}

fn local_of(event: &MessageEvent) -> Option<MessagePeer> {
    match event {
        MessageEvent::OutgoingQueued { message, .. } => Some(message.sender()),
        MessageEvent::IncomingReceived { message, .. }
        | MessageEvent::IncomingFetched { message, .. } => Some(message.recipient()),
        MessageEvent::StatusChanged { .. } => None,
    }
}

pub(crate) fn persona_of(owner: &[u8; 32]) -> String {
    PersonaId::for_master(owner).as_uuid().to_string()
}

#[derive(Debug, thiserror::Error)]
pub enum MessageStoreError {
    #[error("the message journal owner is unavailable")]
    Unavailable,
    #[error(transparent)]
    Store(#[from] StoreError),
    #[error(transparent)]
    Replay(#[from] signalman::message::MessageError),
    #[error(transparent)]
    Io(#[from] std::io::Error),
    #[error("a contact requires an authenticated sender key")]
    UnprovenContact,
}

#[cfg(test)]
mod tests;
