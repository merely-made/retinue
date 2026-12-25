#![forbid(unsafe_code)]

mod account;
mod contact;
mod merge;
mod message;
mod radio;

use std::collections::{BTreeMap, BTreeSet};

use gaz::{Contact, ContactBook, PersonaScope};
use mere::session::SessionGraph;
use mere_records::changes::check_all;
use mere_records::keyed::{Merging, Records, Vocabulary};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;
use signalman_messages::{MessageBook, MessageDirection, MessageRecord};

pub use account::{accounts, put_account};
pub use contact::{put_contact, remove_contact};
pub use merge::Conversations;
pub use message::{ClipId, holds, put_message, put_status, put_voice, voices};
pub use radio::{put_radio, put_radio_text, radios, text_id};
pub use signalman_messages::account::{Account, AccountId};
pub use signalman_messages::radio::{EVERYONE, RadioAccount, RadioAddress, RadioReach, RadioText};

pub const DOMAIN: &str = "conversations";
pub const VOCABULARY: Vocabulary = Vocabulary {
    prefix: "mere://conversations/signalman/",
    class: "https://mere.computer/ns/conversations#ConversationRecord",
    body: "https://mere.computer/ns/conversations#record",
};

#[derive(Clone, Debug, PartialEq)]
pub struct Correspondence {
    pub accounts: BTreeMap<AccountId, Account>,
    pub book: MessageBook,
    pub contacts: ContactBook,
    pub radios: BTreeMap<RadioAddress, BTreeMap<String, RadioText>>,
}

pub fn join(
    records: &Records,
    scope: PersonaScope,
    clip: impl Fn(&ClipId) -> Option<Vec<u8>>,
) -> Result<Correspondence, String> {
    let accounts = account::accounts(records)?;
    let mut contacts = ContactBook::new(scope);
    let mut messages: Vec<MessageRecord> = Vec::new();
    let mut statuses = 0;
    for (key, body) in &records.0 {
        match key.split_once('/').map(|(kind, _)| kind) {
            Some("account" | "radio") => {}
            Some("message") => messages.push(message::read(records, key, &accounts, &clip)?),
            Some("status") => statuses += 1,
            Some("voice") => {}
            Some("contact") => {
                let contact: Contact = contact::read(key, body)?;
                contacts.insert(contact);
            }
            _ => return Err(format!("{key} is not a conversation record")),
        }
    }
    if statuses != messages.len() {
        return Err("a status belongs to no message".into());
    }
    // A message between two of the person's own stations is kept by both.
    let sent: BTreeSet<_> = messages
        .iter()
        .filter(|one| one.direction == MessageDirection::Outgoing)
        .map(|one| one.message.id())
        .collect();
    messages.retain(|one| {
        one.direction == MessageDirection::Outgoing || !sent.contains(&one.message.id())
    });
    let book = MessageBook::restore(messages).map_err(|error| error.to_string())?;
    Ok(Correspondence {
        accounts,
        book,
        contacts,
        radios: radio::radios(records)?,
    })
}

pub fn validate(records: &Records) -> Result<(), String> {
    check_all(&Conversations, records)
}

pub fn read<G: SessionGraph>(graph: &G) -> Result<Records, String> {
    VOCABULARY.read(graph)
}

pub fn write<G: SessionGraph>(graph: &mut G, wanted: &Records) -> Result<(), String> {
    Conversations.validate(wanted)?;
    VOCABULARY.write(graph, wanted)
}

fn value<T: Serialize>(value: &T) -> Result<Value, String> {
    serde_json::to_value(value).map_err(|error| error.to_string())
}

fn parse<T: DeserializeOwned>(key: &str, body: &Value) -> Result<T, String> {
    serde_json::from_value(body.clone()).map_err(|error| format!("{key}: {error}"))
}

#[cfg(test)]
mod tests;
