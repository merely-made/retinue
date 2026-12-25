//! Stock Meshtastic and MeshCore radios, which hold their own keys, and the
//! short texts they carry.

use std::fmt;
use std::str::FromStr;

use insigne::DerivedKeyAttestation;
use serde::{Deserialize, Serialize};

use crate::account::ACCOUNT_NAMESPACE;

/// The address a Meshtastic text to the whole channel is sent to.
pub const EVERYONE: &str = "ffffffff";
const LONGEST_TEXT: usize = 232;

/// The public address a stock radio reports.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum RadioAddress {
    Meshtastic(u32),
    MeshCore([u8; 32]),
}

impl RadioAddress {
    /// What the person's key attests to say that this radio is theirs.
    pub fn salt(&self) -> Vec<u8> {
        format!("{ACCOUNT_NAMESPACE}{self}").into_bytes()
    }

    /// Whether `text` is an address on the same kind of radio.
    fn like(&self, text: &str) -> bool {
        let kind = match self {
            Self::Meshtastic(_) => "meshtastic",
            Self::MeshCore(_) => "meshcore",
        };
        format!("{kind}/{text}").parse::<Self>().is_ok()
    }
}

impl fmt::Display for RadioAddress {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Meshtastic(node) => write!(f, "meshtastic/{node:08x}"),
            Self::MeshCore(key) => write!(f, "meshcore/{}", hex::encode(key)),
        }
    }
}

impl FromStr for RadioAddress {
    type Err = String;

    fn from_str(text: &str) -> Result<Self, String> {
        let read = match text.split_once('/') {
            Some(("meshtastic", node)) => u32::from_str_radix(node, 16)
                .ok()
                .filter(|node| *node != 0 && *node != u32::MAX)
                .map(Self::Meshtastic),
            Some(("meshcore", key)) => {
                let mut bytes = [0; 32];
                hex::decode_to_slice(key, &mut bytes)
                    .ok()
                    .filter(|()| bytes != [0; 32])
                    .map(|()| Self::MeshCore(bytes))
            }
            _ => None,
        };
        read.filter(|address| address.to_string() == text)
            .ok_or_else(|| format!("{text} is not a radio's address"))
    }
}

/// A person's word that a radio is theirs. The radio itself has agreed to
/// nothing, because its firmware signs nothing for Signalman.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct RadioAccount {
    #[serde(skip)]
    address: RadioAddress,
    claimed: DerivedKeyAttestation,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Kept {
    claimed: DerivedKeyAttestation,
}

impl RadioAccount {
    pub fn new(address: RadioAddress, claimed: DerivedKeyAttestation) -> Result<Self, String> {
        claimed
            .check(&address.salt())
            .map_err(|error| format!("the person has not claimed {address}: {error:?}"))?;
        Ok(Self { address, claimed })
    }

    pub fn read<'de, D: serde::Deserializer<'de>>(
        address: RadioAddress,
        from: D,
    ) -> Result<Self, String> {
        let kept = Kept::deserialize(from).map_err(|error| error.to_string())?;
        Self::new(address, kept.claimed)
    }

    pub fn address(&self) -> RadioAddress {
        self.address
    }

    pub fn owner(&self) -> &[u8; 32] {
        self.claimed.master()
    }
}

/// How far a text has come, as the radio reported it.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RadioReach {
    Queued,
    Unknown,
    Failed(String),
    Handed,
    Acknowledged,
    Received,
}

/// One text as a radio sent or received it.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct RadioText {
    /// The name the person gave to the group of radios this one talks with.
    pub realm: String,
    pub channel: Option<u8>,
    /// Who the conversation is with, or [`EVERYONE`].
    pub peer: String,
    /// Who wrote it, when the radio's owner did not.
    pub author: Option<String>,
    pub id: String,
    pub at_unix_ms: Option<u64>,
    pub text: String,
    pub reach: RadioReach,
}

impl RadioText {
    pub fn outgoing(&self) -> bool {
        self.author.is_none()
    }

    pub fn check(&self, radio: &RadioAddress) -> Result<(), &'static str> {
        let word = |text: &str, longest: usize| {
            (1..=longest).contains(&text.len()) && text.bytes().all(|byte| byte.is_ascii_graphic())
        };
        let on_channel = matches!(radio, RadioAddress::Meshtastic(_));
        let everyone = on_channel && self.peer == EVERYONE;
        if !word(&self.realm, 128) || !word(&self.id, 160) {
            return Err("a text names no radio group or has no id");
        }
        if self.channel.is_some() != on_channel || self.channel.is_some_and(|channel| channel > 7) {
            return Err("a text is on a channel its radio does not have");
        }
        if !everyone && !radio.like(&self.peer) {
            return Err("a text is with nobody this radio can reach");
        }
        match &self.author {
            Some(author) if !radio.like(author) || !(everyone || *author == self.peer) => {
                return Err("a text was not written by the one it came from");
            }
            _ => {}
        }
        if self.outgoing() == (self.reach == RadioReach::Received) {
            return Err("a text was both sent and received");
        }
        if self.text.is_empty() || self.text.len() > LONGEST_TEXT || self.text.contains('\0') {
            return Err("a text is empty or longer than a radio carries");
        }
        match &self.reach {
            RadioReach::Failed(why) if why.len() > 1024 => Err("a failure is told at length"),
            _ => Ok(()),
        }
    }
}
