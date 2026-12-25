use mere_records::changes::{ByRecord, Fault, Look};
use mere_records::keyed::{Merging, Records, Sides};
use serde_json::Value;

use crate::{account, contact, message, radio, validate};

#[derive(Clone, Copy, Debug, Default)]
pub struct Conversations;

impl Merging for Conversations {
    fn validate(&self, records: &Records) -> Result<(), String> {
        validate(records)
    }

    fn by_record(&self) -> Option<&dyn ByRecord> {
        Some(self)
    }

    fn both_changed(&self, key: &str, sides: Sides<'_>) -> Option<Option<Value>> {
        match key.split('/').next()? {
            "contact" => Some(contact::both_changed(&sides)),
            "status" => Some(sides.latest(message::reach)),
            "message" => Some(sides.latest(message::earliness)),
            "radio" => Some(sides.latest(radio::reach)),
            "account" | "voice" => Some(sides.latest(|_| None)),
            _ => None,
        }
    }
}

impl ByRecord for Conversations {
    fn together<'k>(&self, key: &'k str) -> &'k str {
        match key.split_once('/') {
            Some(("message" | "status" | "voice", rest)) => rest,
            _ => key,
        }
    }

    fn check(
        &self,
        key: &str,
        _was: Option<&Value>,
        is: Option<&Value>,
        look: &Look<'_>,
    ) -> Result<(), Fault> {
        match key.split_once('/') {
            Some(("account", _)) => account::check(key, is, look),
            Some(("message" | "status" | "voice", rest)) => message::check(rest, look),
            Some(("radio", _)) => radio::check(key, is, look),
            Some(("contact", _)) => {
                is.map_or(Ok(()), |body| contact::read(key, body).map(drop))?;
                Ok(())
            }
            _ if is.is_none() => Ok(()),
            _ => Err(format!("{key} is not a conversation record").into()),
        }
    }
}
