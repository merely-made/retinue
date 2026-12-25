use std::collections::BTreeMap;

use mere_records::changes::{Fault, Look};
use mere_records::keyed::Records;
use serde_json::Value;
use sha2::{Digest, Sha256};
use signalman_messages::radio::{RadioAccount, RadioAddress, RadioReach, RadioText};

use crate::{parse, value};

pub fn put_radio(records: &mut Records, radio: &RadioAccount) -> Result<(), String> {
    let key = account_key(&radio.address());
    records.0.insert(key, value(radio)?);
    Ok(())
}

/// Keeps a text, or how far one that is already kept has come.
pub fn put_radio_text(
    records: &mut Records,
    radio: &RadioAddress,
    text: &RadioText,
) -> Result<(), String> {
    text.check(radio)?;
    records
        .0
        .insert(format!("radio/{radio}/{}", text_id(text)), value(text)?);
    Ok(())
}

/// Every radio the person said is theirs, with its texts by [`text_id`].
pub fn radios(
    records: &Records,
) -> Result<BTreeMap<RadioAddress, BTreeMap<String, RadioText>>, String> {
    let mut radios = BTreeMap::new();
    for (key, body) in &records.0 {
        if let Some(address) = account_address(key) {
            radios.insert(read(address?, key, body)?.address(), BTreeMap::new());
        }
    }
    for (rest, _) in records.of("radio") {
        let key = format!("radio/{rest}");
        let (radio, id) = named(&key)?;
        let texts = radios.get_mut(&radio);
        let texts = texts.ok_or_else(|| format!("{key} came by an unconfirmed radio"))?;
        texts.insert(id.to_owned(), records.get(&key)?);
    }
    Ok(radios)
}

/// Names a text by what never changes about it. The radio's own id is not
/// enough: each journal numbers the texts it sends from one.
pub fn text_id(text: &RadioText) -> String {
    let named = (
        &text.realm,
        text.channel,
        &text.peer,
        &text.author,
        &text.id,
        text.at_unix_ms,
        &text.text,
    );
    let named = serde_json::to_vec(&named).expect("plain values are written");
    hex::encode(&Sha256::digest(named)[..16])
}

/// The radio an account record is for, or nothing for a Reticulum station.
pub(crate) fn account_address(key: &str) -> Option<Result<RadioAddress, String>> {
    let address = key.strip_prefix("account/")?;
    (!address.starts_with("reticulum/")).then(|| address.parse())
}

pub(crate) fn read(address: RadioAddress, key: &str, body: &Value) -> Result<RadioAccount, String> {
    RadioAccount::read(address, body).map_err(|error| format!("{key}: {error}"))
}

pub(crate) fn check(key: &str, is: Option<&Value>, look: &Look<'_>) -> Result<(), Fault> {
    let (radio, id) = named(key)?;
    let Some(body) = is else {
        return Ok(());
    };
    let text: RadioText = parse(key, body)?;
    text.check(&radio)
        .map_err(|error| format!("{key}: {error}"))?;
    if text_id(&text) != id {
        return Err(format!("{key} is another text").into());
    }
    match look.each([&account_key(&radio)])? {
        [Some(_)] => Ok(()),
        [None] => Err(format!("{key} came by an unconfirmed radio").into()),
    }
}

pub(crate) fn reach(text: &Value) -> Option<u64> {
    let text: RadioText = serde_json::from_value(text.clone()).ok()?;
    Some(match text.reach {
        RadioReach::Queued => 0,
        RadioReach::Unknown => 1,
        RadioReach::Failed(_) => 2,
        RadioReach::Handed => 3,
        RadioReach::Acknowledged | RadioReach::Received => 4,
    })
}

fn account_key(radio: &RadioAddress) -> String {
    format!("account/{radio}")
}

fn named(key: &str) -> Result<(RadioAddress, &str), String> {
    key.strip_prefix("radio/")
        .and_then(|rest| rest.rsplit_once('/'))
        .ok_or_else(|| format!("{key} names no text"))
        .and_then(|(radio, id)| Ok((radio.parse()?, id)))
}
