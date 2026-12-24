use std::collections::BTreeMap;
use std::fmt;

use insigne::DerivedKeyAttestation;
use mere_records::keyed::Records;
use outrider::delivery_destination;
use retinue::identity::Identity;
use serde::{Deserialize, Serialize};
use signalman_messages::MessagePeer;

use crate::{parse, value};

const RETICULUM: &str = "account/reticulum/";

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct AccountId(pub [u8; 16]);

impl fmt::Display for AccountId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&hex::encode(self.0))
    }
}

/// A Reticulum station that the person's own key vouches for.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Account {
    #[serde(with = "hex::serde")]
    exchange: [u8; 32],
    #[serde(with = "hex::serde")]
    salt: Vec<u8>,
    attestation: DerivedKeyAttestation,
}

impl Account {
    pub fn new(
        exchange: [u8; 32],
        salt: Vec<u8>,
        attestation: DerivedKeyAttestation,
    ) -> Result<Self, String> {
        let account = Self {
            exchange,
            salt,
            attestation,
        };
        account.checked()?;
        Ok(account)
    }

    pub fn owner(&self) -> &[u8; 32] {
        self.attestation.master()
    }

    pub fn peer(&self) -> Result<MessagePeer, String> {
        let signing = *self.attestation.derived();
        let mut public = [0; 64];
        public[..32].copy_from_slice(&self.exchange);
        public[32..].copy_from_slice(&signing);
        let identity = Identity::from_public_bytes(&public)
            .map_err(|error| format!("the station's keys: {error:?}"))?;
        let destination = *delivery_destination(&identity).as_bytes();
        Ok(MessagePeer::new(destination, Some(signing)))
    }

    pub fn id(&self) -> Result<AccountId, String> {
        self.peer().map(|peer| AccountId(peer.destination))
    }

    fn checked(&self) -> Result<AccountId, String> {
        self.attestation
            .check(&self.salt)
            .map_err(|error| format!("the station isn't proven: {error:?}"))?;
        self.id()
    }
}

pub fn put_account(records: &mut Records, account: &Account) -> Result<AccountId, String> {
    let id = account.checked()?;
    records
        .0
        .insert(format!("{RETICULUM}{id}"), value(account)?);
    Ok(id)
}

pub(crate) fn all(records: &Records) -> Result<BTreeMap<AccountId, Account>, String> {
    let mut accounts = BTreeMap::new();
    for (key, body) in &records.0 {
        if !key.starts_with("account/") {
            continue;
        }
        let account: Account = parse(key, body)?;
        let id = account
            .checked()
            .map_err(|error| format!("{key}: {error}"))?;
        if *key != format!("{RETICULUM}{id}") {
            return Err(format!("{key} names another account"));
        }
        accounts.insert(id, account);
    }
    Ok(accounts)
}
