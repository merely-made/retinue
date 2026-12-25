use std::fmt;

use insigne::DerivedKeyAttestation;
use outrider::delivery_destination;
use retinue::identity::{Identity, PrivateIdentity};
use serde::{Deserialize, Serialize};

use crate::MessagePeer;

pub const ACCOUNT_NAMESPACE: &str = "mere/signalman/accounts/v1/";

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct AccountId(pub [u8; 16]);

impl AccountId {
    pub fn of(identity: &Identity) -> Self {
        Self(*delivery_destination(identity).as_bytes())
    }

    /// What the person's key attests to claim this address.
    pub fn salt(&self) -> Vec<u8> {
        format!("{ACCOUNT_NAMESPACE}reticulum/{self}").into_bytes()
    }
}

impl fmt::Display for AccountId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&hex::encode(self.0))
    }
}

/// A Reticulum station and a person who each signed that they belong together.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(try_from = "Kept", into = "Kept")]
pub struct Account {
    id: AccountId,
    signing: [u8; 32],
    kept: Kept,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
struct Kept {
    #[serde(with = "hex::serde")]
    station: [u8; 64],
    claimed: DerivedKeyAttestation,
    #[serde(with = "hex::serde")]
    accepted: [u8; 64],
}

impl Account {
    pub fn link(station: &PrivateIdentity, claimed: DerivedKeyAttestation) -> Result<Self, String> {
        let statement = statement(AccountId::of(station.public()), &claimed);
        Self::try_from(Kept {
            station: station.public().to_public_bytes(),
            accepted: station.sign(&statement),
            claimed,
        })
    }

    /// The station behind a kept account's keys, with neither signature checked.
    pub fn named_station(keys: &str) -> Result<MessagePeer, String> {
        let mut station = [0; 64];
        hex::decode_to_slice(keys, &mut station)
            .map_err(|error| format!("the station's keys: {error}"))?;
        let station = Identity::from_public_bytes(&station)
            .map_err(|error| format!("the station's keys: {error:?}"))?;
        let id = AccountId::of(&station);
        Ok(MessagePeer::new(id.0, Some(*station.ed25519_bytes())))
    }

    pub fn id(&self) -> AccountId {
        self.id
    }

    pub fn owner(&self) -> &[u8; 32] {
        self.kept.claimed.master()
    }

    pub fn peer(&self) -> MessagePeer {
        MessagePeer::new(self.id.0, Some(self.signing))
    }
}

impl From<Account> for Kept {
    fn from(account: Account) -> Self {
        account.kept
    }
}

impl TryFrom<Kept> for Account {
    type Error = String;

    fn try_from(kept: Kept) -> Result<Self, String> {
        let station = Identity::from_public_bytes(&kept.station)
            .map_err(|error| format!("the station's keys: {error:?}"))?;
        let id = AccountId::of(&station);
        kept.claimed
            .check(&id.salt())
            .map_err(|error| format!("the person has not claimed this station: {error:?}"))?;
        if !station.verify(&statement(id, &kept.claimed), &kept.accepted) {
            return Err("the station has not accepted this person".into());
        }
        Ok(Self {
            id,
            signing: *station.ed25519_bytes(),
            kept,
        })
    }
}

fn statement(id: AccountId, claimed: &DerivedKeyAttestation) -> Vec<u8> {
    DerivedKeyAttestation::message(claimed.master(), claimed.derived(), &id.salt())
}
