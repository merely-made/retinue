use crate::stamp::StampCost;
use retinue::endpoint::{
    AcceptedResource, Endpoint, InterfaceId, LinkDelivery, PayloadMode, PeerAnnounce,
    ProofStrategy, ReceivedPayload, ResourceTransferConfig, is_link_setup_timeout,
    is_resource_never_requested,
};
use retinue::hash::AddressHash;
use retinue::identity::{Identity, PrivateIdentity};

use crate::announce::{AnnounceError, DeliveryAnnounce};
use crate::destination::{delivery_destination, delivery_name};
use crate::codec::{
    CodecError, DEFAULT_MAX_MESSAGE_BYTES, DecodedLxmf, LxmfPayload, PreparedLxmf, decode_bounded,
    prepare,
};
use crate::delivered::DeliveredCache;
use crate::inbound::{Verification, check_stamp, unix_now, verify};
use crate::stamp::{MESSAGE_WORKBLOCK_ROUNDS, STAMP_LEN, find_parallel_cost, valid_streamed_cost};
use crate::ticket::{StampFault, StampOutcome, TICKET_LEN, is_ticket_stamp};

pub const LINK_SETUP_ATTEMPTS: u32 = 5;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DirectReceipt {
    pub message_id: [u8; 32],
    pub mode: PayloadMode,
    pub packed: Vec<u8>,
    pub delivered: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ReceivedDirect {
    pub message: DecodedLxmf,
    pub verification: Verification,
    pub source_identity: Option<Identity>,
    pub stamp: Option<StampOutcome>,
    pub mode: PayloadMode,
    pub interface: InterfaceId,
    pub packed: Vec<u8>,
}

pub fn register(
    endpoint: &Endpoint,
    announce: &DeliveryAnnounce,
) -> Result<AddressHash, DirectError> {
    let app_data = announce.encode()?;
    let name = delivery_name();
    let destination = name.destination_hash(endpoint.identity());
    endpoint.register_resource(name.clone(), &app_data);
    endpoint.set_proof_strategy(&name, ProofStrategy::App)?;
    Ok(destination)
}

pub fn announce(endpoint: &Endpoint, announce: &DeliveryAnnounce) -> Result<(), DirectError> {
    endpoint.announce(&delivery_name(), &announce.encode()?);
    Ok(())
}

pub async fn send(
    endpoint: &Endpoint,
    sender: &PrivateIdentity,
    peer: &PeerAnnounce,
    payload: &LxmfPayload,
) -> Result<DirectReceipt, DirectError> {
    send_with_resource_config(
        endpoint,
        sender,
        peer,
        payload,
        ResourceTransferConfig::default(),
    )
    .await
}

pub async fn send_with_resource_config(
    endpoint: &Endpoint,
    sender: &PrivateIdentity,
    peer: &PeerAnnounce,
    payload: &LxmfPayload,
    resource_config: ResourceTransferConfig,
) -> Result<DirectReceipt, DirectError> {
    let (announce, prepared) = prepare_for(endpoint, sender, peer, payload)?;
    if let Some(target) = announce.stamp_cost
        && !is_ticket_stamp(payload.stamp.as_deref())
    {
        let Some(stamp) = payload
            .stamp
            .as_deref()
            .and_then(|stamp| <&[u8; STAMP_LEN]>::try_from(stamp).ok())
        else {
            return Err(DirectError::StampRequired(target));
        };
        if !valid_streamed_cost(
            &prepared.message_id,
            MESSAGE_WORKBLOCK_ROUNDS,
            stamp,
            target,
        ) {
            return Err(DirectError::InvalidStamp);
        }
    }
    finish_send(endpoint, sender, peer, prepared, resource_config).await
}

pub async fn send_stamped(
    endpoint: &Endpoint,
    sender: &PrivateIdentity,
    peer: &PeerAnnounce,
    payload: &LxmfPayload,
    stamp_seed: [u8; STAMP_LEN],
    max_stamp_attempts: u64,
) -> Result<DirectReceipt, DirectError> {
    send_stamped_with_resource_config(
        endpoint,
        sender,
        peer,
        payload,
        stamp_seed,
        max_stamp_attempts,
        ResourceTransferConfig::default(),
    )
    .await
}

pub async fn send_stamped_with_resource_config(
    endpoint: &Endpoint,
    sender: &PrivateIdentity,
    peer: &PeerAnnounce,
    payload: &LxmfPayload,
    stamp_seed: [u8; STAMP_LEN],
    max_stamp_attempts: u64,
    resource_config: ResourceTransferConfig,
) -> Result<DirectReceipt, DirectError> {
    let (announce, prepared) = prepare_for(endpoint, sender, peer, payload)?;
    let ticketed = is_ticket_stamp(payload.stamp.as_deref());
    let prepared = match announce.stamp_cost.filter(|_| !ticketed) {
        Some(target) => {
            let (stamp, _) = find_parallel_cost(
                &prepared.message_id,
                MESSAGE_WORKBLOCK_ROUNDS,
                target,
                stamp_seed,
                max_stamp_attempts,
            )
            .ok_or(DirectError::StampBudgetExhausted)?;
            prepared.with_stamp(&stamp)
        }
        None => prepared,
    };
    finish_send(endpoint, sender, peer, prepared, resource_config).await
}

fn prepare_for(
    endpoint: &Endpoint,
    sender: &PrivateIdentity,
    peer: &PeerAnnounce,
    payload: &LxmfPayload,
) -> Result<(DeliveryAnnounce, PreparedLxmf), DirectError> {
    if sender.public() != endpoint.identity() {
        return Err(DirectError::LocalIdentityMismatch);
    }
    if peer.destination != delivery_destination(&peer.identity) {
        return Err(DirectError::WrongDestination);
    }
    let announce = DeliveryAnnounce::decode(&peer.app_data)?;
    let source = delivery_destination(sender.public());
    let prepared = prepare(*peer.destination.as_bytes(), *source.as_bytes(), payload)?;
    Ok((announce, prepared))
}

async fn finish_send(
    endpoint: &Endpoint,
    sender: &PrivateIdentity,
    peer: &PeerAnnounce,
    prepared: PreparedLxmf,
    resource_config: ResourceTransferConfig,
) -> Result<DirectReceipt, DirectError> {
    let message_id = prepared.message_id;
    let signature = sender.sign(prepared.signing_bytes());
    let packed = prepared.finish(signature);
    let mut attempt = 1;
    let receipt = loop {
        match endpoint
            .deliver_payload(peer.destination, peer.identity, &packed, resource_config)
            .await
        {
            Err(error)
                if (is_link_setup_timeout(&error) || is_resource_never_requested(&error))
                    && attempt < LINK_SETUP_ATTEMPTS =>
            {
                attempt += 1;
            }
            result => break result?,
        }
    };
    Ok(DirectReceipt {
        message_id,
        mode: receipt.mode,
        packed,
        delivered: matches!(receipt.delivery, LinkDelivery::Proved { .. }),
    })
}

pub async fn receive(
    endpoint: &Endpoint,
    accepted: AcceptedResource,
    delivered: &DeliveredCache,
    max_message_bytes: usize,
) -> Result<ReceivedDirect, DirectError> {
    receive_with_stamp_cost_and_resource_config(
        endpoint,
        accepted,
        delivered,
        max_message_bytes,
        None,
        ResourceTransferConfig::default(),
    )
    .await
}

pub async fn receive_with_resource_config(
    endpoint: &Endpoint,
    accepted: AcceptedResource,
    delivered: &DeliveredCache,
    max_message_bytes: usize,
    resource_config: ResourceTransferConfig,
) -> Result<ReceivedDirect, DirectError> {
    receive_with_stamp_cost_and_resource_config(
        endpoint,
        accepted,
        delivered,
        max_message_bytes,
        None,
        resource_config,
    )
    .await
}

pub async fn receive_with_stamp_cost(
    endpoint: &Endpoint,
    accepted: AcceptedResource,
    delivered: &DeliveredCache,
    max_message_bytes: usize,
    stamp_cost: Option<StampCost>,
) -> Result<ReceivedDirect, DirectError> {
    receive_with_stamp_cost_and_resource_config(
        endpoint,
        accepted,
        delivered,
        max_message_bytes,
        stamp_cost,
        ResourceTransferConfig::default(),
    )
    .await
}

pub async fn receive_with_stamp_cost_and_resource_config(
    endpoint: &Endpoint,
    accepted: AcceptedResource,
    delivered: &DeliveredCache,
    max_message_bytes: usize,
    stamp_cost: Option<StampCost>,
    resource_config: ResourceTransferConfig,
) -> Result<ReceivedDirect, DirectError> {
    let no_tickets = |_: &AddressHash| Vec::new();
    receive_with_tickets(
        endpoint,
        accepted,
        delivered,
        max_message_bytes,
        stamp_cost,
        no_tickets,
        resource_config,
    )
    .await
}

pub async fn receive_with_tickets(
    endpoint: &Endpoint,
    mut accepted: AcceptedResource,
    delivered: &DeliveredCache,
    max_message_bytes: usize,
    stamp_cost: Option<StampCost>,
    inbound_tickets: impl Fn(&AddressHash) -> Vec<[u8; TICKET_LEN]>,
    resource_config: ResourceTransferConfig,
) -> Result<ReceivedDirect, DirectError> {
    let local_destination = delivery_destination(endpoint.identity());
    if accepted.destination != local_destination {
        return Err(DirectError::WrongDestination);
    }
    let interface = accepted.interface;
    accepted.session.set_config(resource_config);
    let (mode, packed) = match accepted.session.receive().await? {
        ReceivedPayload::Data(bytes) => {
            accepted.session.prove_data()?;
            (PayloadMode::Data, bytes)
        }
        ReceivedPayload::Resource(bytes) => (PayloadMode::Resource, bytes),
    };
    let message = decode_bounded(&packed, max_message_bytes.min(DEFAULT_MAX_MESSAGE_BYTES))?;
    if message.destination != *local_destination.as_bytes() {
        return Err(DirectError::WrongDestination);
    }
    let source = AddressHash::from_bytes(message.source);
    let identified = accepted.session.identified_peer();
    let source_identity = crate::announce::resolve_source_with_link(endpoint, source, identified);
    let verification = verify(&message, source_identity.as_ref());
    if verification == Verification::SignatureInvalid {
        return Err(DirectError::BadSignature);
    }
    let stamp =
        check_stamp(&message, stamp_cost, &inbound_tickets(&source)).map_err(
            |fault| match fault {
                StampFault::Missing => DirectError::StampRequired(stamp_cost.unwrap_or_default()),
                StampFault::Invalid => DirectError::InvalidStamp,
            },
        )?;
    if verification == Verification::Verified && !delivered.admit(message.message_id, unix_now()) {
        return Err(DirectError::Duplicate(message.message_id));
    }
    Ok(ReceivedDirect {
        message,
        verification,
        source_identity,
        stamp,
        mode,
        interface,
        packed,
    })
}

#[derive(Debug, thiserror::Error)]
pub enum DirectError {
    #[error("Retinue delivery failed: {0}")]
    Io(#[from] std::io::Error),
    #[error(transparent)]
    Announce(#[from] AnnounceError),
    #[error(transparent)]
    Codec(#[from] CodecError),
    #[error("the sender identity is not the endpoint identity")]
    LocalIdentityMismatch,
    #[error("the session or announce is not for the expected lxmf.delivery destination")]
    WrongDestination,
    #[error("the LXMF signature does not verify against the announced source identity")]
    BadSignature,
    #[error("the message was already delivered here")]
    Duplicate([u8; 32]),
    #[error("the peer requires a direct-delivery stamp with cost {0}")]
    StampRequired(StampCost),
    #[error("the direct-delivery stamp is invalid")]
    InvalidStamp,
    #[error("the configured proof-of-work attempt budget was exhausted")]
    StampBudgetExhausted,
}
