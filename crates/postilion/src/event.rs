use outrider::{DeliveryAnnounce, LxmfPayload, delivery_destination};
use retinue::endpoint::PeerAnnounce;
use retinue::hash::AddressHash;

#[derive(Clone, Debug)]
pub struct Peer {
    pub destination: AddressHash,
    pub stamp_cost: Option<retinue::stamp::StampCost>,
    pub name: Option<String>,
    pub announce: PeerAnnounce,
}

impl Peer {
    pub(crate) fn from_announce(announce: PeerAnnounce) -> Self {
        let decoded = (announce.destination == delivery_destination(&announce.identity))
            .then(|| DeliveryAnnounce::decode(&announce.app_data).ok())
            .flatten();
        Self {
            destination: announce.destination,
            stamp_cost: decoded.as_ref().and_then(|delivery| delivery.stamp_cost),
            name: decoded
                .and_then(|delivery| delivery.display_name)
                .and_then(|bytes| String::from_utf8(bytes).ok()),
            announce,
        }
    }
}

#[allow(clippy::large_enum_variant)]
#[derive(Clone, Debug)]
pub enum Event {
    PeerAppeared(Peer),
    Message {
        message_id: [u8; 32],
        from: AddressHash,
        sender_identity: [u8; 32],
        mode: retinue::endpoint::PayloadMode,
        payload: LxmfPayload,
    },
    Dropped(String),
}

impl Event {
    pub fn authenticated_message(received: outrider::ReceivedDirect) -> Self {
        let Some(identity) = received.source_identity else {
            return Self::Dropped(format!(
                "message from {} is unverified",
                AddressHash::from_bytes(received.message.source)
            ));
        };
        Self::Message {
            message_id: received.message.message_id,
            from: delivery_destination(&identity),
            sender_identity: *identity.ed25519_bytes(),
            mode: received.mode,
            payload: received.message.payload,
        }
    }
}

#[derive(Clone, Debug)]
pub enum Sent {
    HandedToRadio {
        message_id: [u8; 32],
        mode: retinue::endpoint::PayloadMode,
    },
    NoSuchPeer,
}

impl Sent {
    pub fn handed_to_radio(receipt: outrider::DirectReceipt) -> Self {
        Self::HandedToRadio {
            message_id: receipt.message_id,
            mode: receipt.mode,
        }
    }
}
