use mere_records::keyed::{Merging, Records, Sides};
use serde_json::Value;

use crate::{contact, message, validate};

#[derive(Clone, Copy, Debug, Default)]
pub struct Conversations;

impl Merging for Conversations {
    fn validate(&self, records: &Records) -> Result<(), String> {
        validate(records)
    }

    fn both_changed(&self, key: &str, sides: Sides<'_>) -> Option<Option<Value>> {
        match key.split('/').next()? {
            "contact" => Some(contact::both_changed(&sides)),
            "status" => Some(sides.latest(message::reach)),
            "message" => Some(sides.latest(message::earliness)),
            "account" | "voice" => Some(sides.latest(|_| None)),
            _ => None,
        }
    }
}
