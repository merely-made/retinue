use std::collections::BTreeSet;

use gaz::{Anchor, Contact};
use mere_records::keyed::{Records, Sides};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{parse, value};

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Kept {
    edited_unix_ms: u64,
    contact: Contact,
}

pub fn put_contact(
    records: &mut Records,
    contact: &Contact,
    edited_unix_ms: u64,
) -> Result<(), String> {
    let kept = Kept {
        edited_unix_ms,
        contact: contact.clone(),
    };
    records.0.insert(key(contact.anchor()), value(&kept)?);
    Ok(())
}

pub fn remove_contact(records: &mut Records, anchor: &Anchor) -> bool {
    records.0.remove(&key(anchor)).is_some()
}

pub(crate) fn read(at: &str, body: &Value) -> Result<Contact, String> {
    let kept: Kept = parse(at, body)?;
    if at != key(kept.contact.anchor()) {
        return Err(format!("{at} names another contact"));
    }
    Ok(kept.contact)
}

/// The later edit names the contact; addresses and keys from both are kept.
pub(crate) fn both_changed(sides: &Sides<'_>) -> Option<Value> {
    let (Some(ours), Some(theirs)) = (sides.ours, sides.theirs) else {
        return sides.ours.or(sides.theirs).cloned();
    };
    let edited = |body: &Value| body["edited_unix_ms"].as_u64();
    let later = sides.latest(edited)?;
    let earlier = if later == *ours { theirs } else { ours };
    let mut merged = later.clone();
    for (list, name) in [
        ("handles", None),
        ("endpoints", Some("address")),
        ("attested", Some("key")),
    ] {
        let joined = field(sides, list).list();
        merged["contact"][list] = once(&later["contact"][list], joined, name);
    }
    let (kept, other) = (&later["contact"], &earlier["contact"]);
    if extends(&other["root_line"], &kept["root_line"]) {
        merged["contact"]["root_line"] = other["root_line"].clone();
    }
    let last = |body: &Value| body["last_contact_ms"].as_u64();
    merged["contact"]["last_contact_ms"] = last(kept).max(last(other)).into();
    let whole = serde_json::from_value::<Kept>(merged.clone()).is_ok();
    Some(if whole { merged } else { later })
}

fn field<'a>(sides: &Sides<'a>, name: &str) -> Sides<'a> {
    let of = |side: Option<&'a Value>| side.and_then(|body| body["contact"].get(name));
    Sides {
        shared: sides.shared.iter().map(|side| of(*side)).collect(),
        ours: of(sides.ours),
        theirs: of(sides.theirs),
    }
}

fn once(first: &Value, joined: Vec<Value>, name: Option<&str>) -> Value {
    let Some(name) = name else {
        return joined.into();
    };
    let mut seen = BTreeSet::new();
    let first = first.as_array().cloned().unwrap_or_default();
    let mut items = first
        .into_iter()
        .filter(|item| joined.contains(item))
        .collect::<Vec<_>>();
    items.extend(joined);
    items.retain(|item| seen.insert(item[name].to_string()));
    items.into()
}

fn extends(longer: &Value, shorter: &Value) -> bool {
    match (longer.as_array(), shorter.as_array()) {
        (Some(longer), Some(shorter)) => {
            longer.len() > shorter.len() && longer.starts_with(shorter)
        }
        _ => false,
    }
}

fn key(anchor: &Anchor) -> String {
    format!("contact/{anchor}")
}
