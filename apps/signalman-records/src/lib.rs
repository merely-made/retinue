#![forbid(unsafe_code)]

mod account;
mod contact;
mod merge;
mod message;

use std::collections::{BTreeMap, BTreeSet};

use gaz::{Contact, ContactBook, PersonaScope};
use mere::session::SessionGraph;
use mere_records::keyed::{Merging, Records, Vocabulary};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;
use signalman_messages::{MessageBook, MessageRecord};

pub use account::{accounts, put_account};
pub use contact::{put_contact, remove_contact};
pub use merge::Conversations;
pub use message::{ClipId, holds, put_message, put_status, put_voice, voice, voices};
pub use signalman_messages::account::{Account, AccountId};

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
            Some("account") => {}
            Some("message") => messages.push(message::read(records, key, &accounts, &clip)?),
            Some("status") => statuses += 1,
            Some("voice") => message::check_voice(key, body)?,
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
    let book = MessageBook::restore(messages).map_err(|error| error.to_string())?;
    Ok(Correspondence {
        accounts,
        book,
        contacts,
    })
}

pub fn validate(records: &Records) -> Result<(), String> {
    let held = join(records, PersonaScope::new(DOMAIN), |_| None)?;
    let owners: BTreeSet<_> = held.accounts.values().map(Account::owner).collect();
    if owners.len() > 1 {
        return Err("the accounts belong to more than one person".into());
    }
    let named = message::clips(records)?;
    let kept: BTreeSet<ClipId> = records
        .of("voice")
        .map(|(id, _)| id.parse())
        .collect::<Result<_, _>>()?;
    if named != kept {
        return Err("the voice clips and the messages that name them differ".into());
    }
    Ok(())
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
