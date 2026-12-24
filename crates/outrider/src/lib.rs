#![forbid(unsafe_code)]

#![cfg_attr(all(not(feature = "codec"), not(test)), no_std)]

extern crate alloc;

pub mod destination;
pub mod fields;
pub mod portable;
pub mod stamp;
pub mod ticket;

#[cfg(feature = "std")]
pub mod announce;
#[cfg(feature = "codec")]
pub mod codec;
#[cfg(feature = "std")]
pub mod delivered;
#[cfg(feature = "std")]
pub mod direct;
#[cfg(feature = "std")]
pub mod inbound;
#[cfg(feature = "std")]
pub mod opportunistic;
#[cfg(feature = "std")]
pub mod propagation;
#[cfg(feature = "voice")]
pub mod voice;

#[cfg(not(feature = "codec"))]
pub use portable::{CodecError, DESTINATION_LEN, HEADER_LEN, SIGNATURE_LEN, SOURCE_LEN};

#[cfg(feature = "std")]
pub use announce::{
    AnnounceError, DEFAULT_MAX_ANNOUNCE_BYTES, DeliveryAnnounce, resolve_source,
    resolve_source_with_link,
};
#[cfg(feature = "codec")]
pub use codec::{
    CodecError, DEFAULT_MAX_MESSAGE_BYTES, DESTINATION_LEN, DecodedLxmf, HEADER_LEN, LxmfPayload,
    PreparedLxmf, SIGNATURE_LEN, SOURCE_LEN, decode, decode_bounded, prepare,
};
#[cfg(feature = "std")]
pub use delivered::{
    DEFAULT_MAX_DELIVERED_IDS, DELIVERED_EXPIRY_SECONDS, DeliveredCache, DeliveredSnapshotError,
};
#[cfg(feature = "std")]
pub use direct::receive_with_tickets as receive_direct_with_tickets;
#[cfg(feature = "std")]
pub use direct::{
    DirectError, DirectReceipt, ReceivedDirect, announce as announce_delivery,
    receive as receive_direct, receive_with_resource_config as receive_direct_with_resource_config,
    receive_with_stamp_cost as receive_direct_with_stamp_cost,
    receive_with_stamp_cost_and_resource_config as receive_direct_with_stamp_cost_and_resource_config,
    register as register_delivery, send as send_direct, send_stamped as send_direct_stamped,
    send_stamped_with_resource_config as send_direct_stamped_with_resource_config,
    send_with_resource_config as send_direct_with_resource_config,
};
#[cfg(feature = "std")]
pub use inbound::{Verification, reverify, verify as verify_message};
#[cfg(feature = "std")]
pub use opportunistic::receive_with_tickets as receive_opportunistic_with_tickets;
#[cfg(feature = "std")]
pub use opportunistic::{
    OpportunisticError, OpportunisticReceipt, ReceivedOpportunistic,
    receive as receive_opportunistic,
    receive_with_stamp_cost as receive_opportunistic_with_stamp_cost,
    register as register_opportunistic, send as send_opportunistic,
    send_stamped as send_opportunistic_stamped,
};
#[cfg(feature = "std")]
pub use propagation::{
    Acknowledgement, DEFAULT_MAX_PROPAGATION_ANNOUNCE_BYTES, DEFAULT_MAX_PROPAGATION_BATCH_BYTES,
    DEFAULT_MAX_PROPAGATION_ENTRIES, DEFAULT_MAX_PROPAGATION_STORE_SNAPSHOT_BYTES,
    DEFAULT_MAX_STORED_MESSAGE_BYTES, FETCH_LIMIT, FETCH_PATH_HASH, FetchPolicy,
    FetchedPropagation, MIN_ENCRYPTED_MESSAGE_BYTES, NodePolicy, PROPAGATION_IMPL_NAME,
    PROPAGATION_METADATA_IMPL_NAME, PROPAGATION_METADATA_NAME, PROPAGATION_METADATA_VERSION,
    PreparedPropagation, PropagationAnnounce, PropagationBatch, PropagationCost, PropagationCosts,
    PropagationEntry, PropagationError, PropagationFetchReceipt, PropagationMessage,
    PropagationNode, PropagationStamps, PropagationStore, PropagationStoreLimits,
    PropagationSubmitReceipt, ReceivedPropagationBatch, RejectedPropagation, ServedFetch,
    StoreReceipt, StoreRestoreReceipt, announce_propagation, delivery_stamp_valid,
    fetch as fetch_propagation, prepare_propagation, prepare_propagation_with,
    propagation_destination, propagation_name, receive_submission, register_propagation,
    serve_fetch, submit as submit_propagation,
    submit_with_resource_config as submit_propagation_with_resource_config,
};
#[cfg(feature = "std")]
pub use propagation::{PAPER_MDU, PreparedPaper, URI_SCHEMA, prepare_paper, prepare_paper_with};
pub use destination::{delivery_destination, delivery_name};
pub use retinue::stamp::StampCost;
pub use stamp::{
    Derivation as StampDerivation, MESSAGE_WORKBLOCK_ROUNDS, PROPAGATION_WORKBLOCK_ROUNDS,
    STAMP_LEN, WORKBLOCK_BYTES_PER_ROUND, find as find_stamp, find_streamed as find_stamp_streamed,
    propagation_valid, propagation_value, valid as stamp_valid, value as stamp_value,
    value_streamed as stamp_value_streamed, workblock,
};
pub use ticket::{
    COST_TICKET, FIELD_TICKET, StampFault, StampOutcome, TICKET_LEN, Ticket, check_stamp,
    ticket_stamp,
};
#[cfg(feature = "std")]
pub use ticket::{TicketBook, TicketBookError};
