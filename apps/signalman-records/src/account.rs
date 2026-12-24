use std::collections::BTreeMap;

use mere_records::keyed::Records;
use signalman_messages::account::{Account, AccountId};

use crate::{parse, value};

const RETICULUM: &str = "account/reticulum/";

pub fn put_account(records: &mut Records, account: &Account) -> Result<(), String> {
    let key = format!("{RETICULUM}{}", account.id());
    records.0.insert(key, value(account)?);
    Ok(())
}

pub fn accounts(records: &Records) -> Result<BTreeMap<AccountId, Account>, String> {
    let mut accounts = BTreeMap::new();
    for (key, body) in &records.0 {
        if !key.starts_with("account/") {
            continue;
        }
        let account: Account = parse(key, body)?;
        if *key != format!("{RETICULUM}{}", account.id()) {
            return Err(format!("{key} names another account"));
        }
        accounts.insert(account.id(), account);
    }
    Ok(accounts)
}
