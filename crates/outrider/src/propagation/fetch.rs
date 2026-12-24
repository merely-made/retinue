use crate::stamp::StampCost;
use retinue::endpoint::{Endpoint, PeerAnnounce, ResourceTransferConfig};
use retinue::hash::{AddressHash, NameHash, full_hash};
use retinue::identity::Identity;
use rmpv::Value;

use super::msgpack::{decode_entry_response, decode_id_response, encode_fetch_request};
use super::{
    DEFAULT_MAX_PROPAGATION_BATCH_BYTES, FETCH_LIMIT, PropagationAnnounce, PropagationError,
    PropagationMessage, propagation_destination,
};
use crate::announce::resolve_source;
use crate::destination::{delivery_destination, delivery_name};
use crate::codec::{DEFAULT_MAX_MESSAGE_BYTES, DecodedLxmf};
use crate::inbound::{Verification, check_stamp, verify};
use crate::ticket::StampOutcome;

#[derive(Clone, Debug)]
pub struct FetchPolicy {
    pub max_messages: usize,
    pub transfer_limit_kb: u64,
    pub retain_on_node: bool,
    pub stamp_cost: Option<StampCost>,
    pub max_entry_bytes: usize,
    pub max_message_bytes: usize,
    pub resource: ResourceTransferConfig,
}

impl Default for FetchPolicy {
    fn default() -> Self {
        Self {
            max_messages: usize::MAX,
            transfer_limit_kb: FETCH_LIMIT,
            retain_on_node: false,
            stamp_cost: None,
            max_entry_bytes: DEFAULT_MAX_PROPAGATION_BATCH_BYTES,
            max_message_bytes: DEFAULT_MAX_MESSAGE_BYTES,
            resource: ResourceTransferConfig::default(),
        }
    }
}

#[derive(Clone, Debug)]
pub struct FetchedPropagation {
    pub transient_id: [u8; 32],
    pub entry: PropagationMessage,
    pub message: DecodedLxmf,
    pub verification: Verification,
    pub source_identity: Option<Identity>,
    pub stamp: Option<StampOutcome>,
    pub ratchet_id: Option<NameHash>,
}

#[derive(Debug)]
pub struct RejectedPropagation {
    pub transient_id: [u8; 32],
    pub error: PropagationError,
}

#[derive(Debug)]
pub enum Acknowledgement {
    NotSent,
    Confirmed,
    Failed(PropagationError),
}

#[derive(Debug)]
pub struct PropagationFetchReceipt {
    pub offered: Vec<[u8; 32]>,
    pub haves: Vec<[u8; 32]>,
    pub wants: Vec<[u8; 32]>,
    pub messages: Vec<FetchedPropagation>,
    pub rejected: Vec<RejectedPropagation>,
    pub acknowledgement: Acknowledgement,
}

pub async fn fetch(
    endpoint: &Endpoint,
    node: &PeerAnnounce,
    request_time: f64,
    held: impl Fn(&[u8; 32]) -> bool,
    policy: &FetchPolicy,
) -> Result<PropagationFetchReceipt, PropagationError> {
    if node.destination != propagation_destination(&node.identity) {
        return Err(PropagationError::WrongDestination);
    }
    PropagationAnnounce::decode(&node.app_data)?;
    if !request_time.is_finite() {
        return Err(PropagationError::InvalidTransferTime);
    }
    if !endpoint.is_registered(&delivery_name()) {
        return Err(PropagationError::DeliveryNotRegistered);
    }

    let mut session = endpoint
        .open_resource(node.destination, node.identity)
        .await?;
    session.set_config(policy.resource);
    session.identify();
    let list = encode_fetch_request(request_time, Value::Array(vec![Value::Nil, Value::Nil]))?;
    let offered = decode_id_response(&session.request_raw(&list).await?.packed)?;
    let mut receipt = PropagationFetchReceipt {
        offered,
        haves: Vec::new(),
        wants: Vec::new(),
        messages: Vec::new(),
        rejected: Vec::new(),
        acknowledgement: Acknowledgement::NotSent,
    };
    if receipt.offered.is_empty() {
        return Ok(receipt);
    }
    for id in &receipt.offered {
        if held(id) {
            if !policy.retain_on_node {
                receipt.haves.push(*id);
            }
        } else if receipt.wants.len() < policy.max_messages {
            receipt.wants.push(*id);
        }
    }

    let get = encode_fetch_request(
        request_time,
        Value::Array(vec![
            id_list(&receipt.wants),
            id_list(&receipt.haves),
            Value::from(policy.transfer_limit_kb),
        ]),
    )?;
    let entries = decode_entry_response(&session.request_raw(&get).await?.packed)?;
    let mut received = Vec::with_capacity(entries.len());
    for bytes in entries {
        let transient_id = full_hash(&bytes);
        received.push(transient_id);
        match open(endpoint, &bytes, &receipt.wants, policy) {
            Ok(fetched) => receipt.messages.push(fetched),
            Err(error) => receipt.rejected.push(RejectedPropagation {
                transient_id,
                error,
            }),
        }
    }

    if !policy.retain_on_node && !received.is_empty() {
        let ack = encode_fetch_request(
            request_time,
            Value::Array(vec![Value::Nil, id_list(&received)]),
        )?;
        receipt.acknowledgement = match session.request_raw(&ack).await {
            Ok(response) => match decode_entry_response(&response.packed) {
                Ok(_) => Acknowledgement::Confirmed,
                Err(error) => Acknowledgement::Failed(error),
            },
            Err(error) => Acknowledgement::Failed(error.into()),
        };
    }
    Ok(receipt)
}

fn open(
    endpoint: &Endpoint,
    bytes: &[u8],
    wants: &[[u8; 32]],
    policy: &FetchPolicy,
) -> Result<FetchedPropagation, PropagationError> {
    let entry = PropagationMessage::decode(bytes, policy.max_entry_bytes)?;
    let transient_id = entry.transient_id();
    if !wants.contains(&transient_id) {
        return Err(PropagationError::UnexpectedTransientId);
    }
    let (message, ratchet_id) = entry.decrypt_for(endpoint, policy.max_message_bytes)?;
    let source_identity = resolve_source(endpoint, AddressHash::from_bytes(message.source));
    let verification = verify(&message, source_identity.as_ref());
    if verification == Verification::SignatureInvalid {
        return Err(PropagationError::BadSignature);
    }
    let stamp = check_stamp(&message, policy.stamp_cost, &[])
        .map_err(|_| PropagationError::InvalidDeliveryStamp)?;
    Ok(FetchedPropagation {
        transient_id,
        entry,
        message,
        verification,
        source_identity,
        stamp,
        ratchet_id,
    })
}

pub fn delivery_stamp_valid(message: &DecodedLxmf, cost: StampCost) -> bool {
    check_stamp(message, Some(cost), &[]).is_ok()
}

impl PropagationMessage {
    pub fn decrypt_for(
        &self,
        endpoint: &Endpoint,
        max_message_bytes: usize,
    ) -> Result<(DecodedLxmf, Option<NameHash>), PropagationError> {
        if self.destination != *delivery_destination(endpoint.identity()).as_bytes() {
            return Err(PropagationError::WrongDestination);
        }
        let (remainder, ratchet_id) = endpoint
            .decrypt_for(&delivery_name(), &self.encrypted)
            .map_err(PropagationError::Decrypt)?;
        Ok((self.open(&remainder, max_message_bytes)?, ratchet_id))
    }
}

fn id_list(ids: &[[u8; 32]]) -> Value {
    Value::Array(ids.iter().map(|id| Value::Binary(id.to_vec())).collect())
}
