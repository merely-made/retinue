use std::collections::BTreeMap;

use mere_records::changes::{Fault, Look};
use mere_records::keyed::Records;
use serde_json::Value;
use signalman_messages::account::{Account, AccountId};

use crate::{parse, radio, value};

const RETICULUM: &str = "account/reticulum/";

pub fn put_account(records: &mut Records, account: &Account) -> Result<(), String> {
    records.0.insert(key(account.id()), value(account)?);
    Ok(())
}

pub fn accounts(records: &Records) -> Result<BTreeMap<AccountId, Account>, String> {
    let mut accounts = BTreeMap::new();
    for (key, body) in &records.0 {
        if key.starts_with(RETICULUM) {
            let account = read(key, body)?;
            accounts.insert(account.id(), account);
        }
    }
    Ok(accounts)
}

fn read(key: &str, body: &Value) -> Result<Account, String> {
    let account: Account = parse(key, body)?;
    if key == format!("{RETICULUM}{}", account.id()) {
        Ok(account)
    } else {
        Err(format!("{key} names another account"))
    }
}

pub(crate) fn key(account: AccountId) -> String {
    format!("{RETICULUM}{account}")
}

pub(crate) fn check(key: &str, is: Option<&Value>, look: &Look<'_>) -> Result<(), Fault> {
    let Some(body) = is else {
        let theirs = match key.strip_prefix(RETICULUM) {
            Some(id) => format!("message/{id}/"),
            None => key.replacen("account/", "radio/", 1) + "/",
        };
        return match look.under(&theirs)?.next() {
            Some((message, _)) => Err(format!("{message} belongs to an unknown account").into()),
            None => Ok(()),
        };
    };
    match radio::account_address(key) {
        Some(address) => drop(radio::read(address?, key, body)?),
        None => drop(read(key, body)?),
    }
    for (_, other) in look.under("account/")? {
        if other["claimed"]["master"] != body["claimed"]["master"] {
            return Err("the accounts belong to more than one person".into());
        }
    }
    Ok(())
}
