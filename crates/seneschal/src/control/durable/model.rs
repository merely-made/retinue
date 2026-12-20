use core::fmt;

use crate::store::Slot;
use heapless::Vec;

use super::super::{
    COMMIT_TOKEN_LEN, ConfigGeneration, ControllerId, ControllerRole, MAX_RESULT, NodeId,
    Operation, PublicConfigurationV1, Refusal, Request, Response, ResponseBody, TransactionId,
    VerifiedController,
};

mod admission;
mod codec;
mod commissioning;
mod owner;
mod portable_first_write;
mod recovery;
mod semantic;
#[cfg(test)]
mod sequence_tests;
#[cfg(test)]
mod tests;
mod transaction;
mod transition;
#[cfg(test)]
mod wire_anchors;
pub use codec::{decode_durable, encode_durable, load, next_record};
pub use commissioning::{
    FirstWriteBoot, FirstWriteError, FirstWriteLoadError, OWNER_CLAIM_LEN, OwnerClaim,
    OwnerClaimError, arbitrate_first_write, encode_first_write_state, load_first_write_state,
    next_first_write_record, validate_first_write_state, validate_resumable_first_write_state,
};
pub use owner::{OwnerGrant, VerifiedCounterError};
pub use portable_first_write::{
    AbandonOutcome, AbandonResponse, CLAIM_PROOF_LEN, CLAIM_REQUEST_LEN, ClaimChallenge,
    ClaimProofError, ClaimRequest, ClaimResponse, FIRST_OWNER_VERSION, FirstOwnerRequest,
    FirstOwnerResponse, FirstOwnerWireError, FirstWriteActions, FirstWriteEligibility,
    FirstWriteIo, FirstWritePreparationError, FirstWriteScratch, FirstWriteScratchError,
    FirstWriteStatus, FirstWriteStorageError, FirstWriteStore, INSPECT_RESPONSE_LEN, PairEvidence,
    ResumeOutcome, ResumeResponse, StageOutcome, abandon_first_write, claim_proof_transcript,
    first_write_status, inspect_first_write, resume_first_write, stage_first_write,
};
pub use recovery::{
    BoardRecoveryFacts, RecoveryClause, RecoveryPathFacts, RecoveryPolicy, RecoveryPolicyError,
};
pub use semantic::{SemanticTag, SemanticTagKey};
pub use transition::Transition;

pub const MAX_DURABLE_BODY: usize = 1536;
pub const MAX_OWNER_GRANTS: usize = 4;
pub const MAX_PUBLIC_CONFIG: usize = super::super::PUBLIC_CONFIGURATION_V1_LEN;
pub const MAX_SEALED_CREDENTIALS: usize = 96;
pub const SEMANTIC_TAG_LEN: usize = 16;
pub const CHANGE_ID_LEN: usize = 16;

const MAGIC: [u8; 4] = *b"RHD1";
const VERSION: u8 = 3;
pub const MUTATION_SEQUENCE_WINDOW: u64 = 4096;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChangeId(pub [u8; CHANGE_ID_LEN]);

pub trait AbSlotStore {
    type Error;

    fn read_slot(&mut self, slot: Slot, out: &mut [u8]) -> Result<(), Self::Error>;
    fn erase_slot(&mut self, slot: Slot) -> Result<(), Self::Error>;
    fn program_slot(&mut self, slot: Slot, record: &[u8]) -> Result<(), Self::Error>;
}

#[derive(Clone, PartialEq, Eq)]
pub struct DurableConfig {
    pub public: PublicConfigurationV1,
    pub sealed_credentials: Vec<u8, MAX_SEALED_CREDENTIALS>,
}
impl fmt::Debug for DurableConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DurableConfig")
            .field("public", &self.public)
            .field("sealed_credentials", &"[redacted]")
            .finish()
    }
}
#[derive(Clone, PartialEq, Eq)]
pub struct KnownGood {
    pub generation: ConfigGeneration,
    pub configuration: DurableConfig,
}
impl fmt::Debug for KnownGood {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("KnownGood")
            .field("generation", &self.generation)
            .field("configuration", &self.configuration)
            .finish()
    }
}

#[derive(Clone, PartialEq, Eq)]
struct SemanticKey {
    transaction: TransactionId,
    transaction_sequence: u64,
    expected_generation: ConfigGeneration,
    operation: Operation,
    tag: SemanticTag,
}
impl SemanticKey {
    fn from_request(request: &Request, tag: SemanticTag) -> Self {
        Self {
            transaction: request.transaction,
            transaction_sequence: request.transaction_sequence,
            expected_generation: request.expected_generation,
            operation: request.operation,
            tag,
        }
    }

    fn matches(&self, request: &Request, tag: SemanticTag) -> bool {
        self.transaction == request.transaction
            && self.transaction_sequence == request.transaction_sequence
            && self.expected_generation == request.expected_generation
            && self.operation == request.operation
            && self.tag == tag
    }
}
impl fmt::Debug for SemanticKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SemanticKey")
            .field("transaction", &self.transaction)
            .field("transaction_sequence", &self.transaction_sequence)
            .field("expected_generation", &self.expected_generation)
            .field("operation", &self.operation)
            .field("tag", &self.tag)
            .finish()
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct Provisional {
    controller: ControllerId,
    change: ChangeId,
    semantic: SemanticKey,
    candidate_generation: ConfigGeneration,
    candidate: DurableConfig,
    deadline_ms: u64,
    commit_token: [u8; COMMIT_TOKEN_LEN],
    result: Vec<u8, MAX_RESULT>,
}
impl Provisional {
    pub const fn change(&self) -> ChangeId {
        self.change
    }
    pub const fn candidate_generation(&self) -> ConfigGeneration {
        self.candidate_generation
    }
    pub const fn deadline_ms(&self) -> u64 {
        self.deadline_ms
    }
}
impl fmt::Debug for Provisional {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Provisional")
            .field("controller", &self.controller)
            .field("change", &self.change)
            .field("semantic", &self.semantic)
            .field("candidate_generation", &self.candidate_generation)
            .field("candidate", &self.candidate)
            .field("deadline_ms", &self.deadline_ms)
            .field("commit_token", &"[redacted]")
            .field("result_len", &self.result.len())
            .finish()
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct CachedReceipt {
    controller: ControllerId,
    semantic: SemanticKey,
    body: ReceiptBody,
}
#[derive(Clone, PartialEq, Eq)]
enum ReceiptBody {
    Applied {
        known_good_generation: ConfigGeneration,
        result: Vec<u8, MAX_RESULT>,
    },
    Refused(Refusal),
}
impl fmt::Debug for CachedReceipt {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CachedReceipt")
            .field("controller", &self.controller)
            .field("semantic", &self.semantic)
            .field("body", &"[metadata redacted]")
            .finish()
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct DurableState {
    node: NodeId,
    owner_grants: Vec<OwnerGrant, MAX_OWNER_GRANTS>,
    recovery_policy: RecoveryPolicy,
    known_good: KnownGood,
    generation_watermark: ConfigGeneration,
    provisional: Option<Provisional>,
    receipt: Option<CachedReceipt>,
}
impl fmt::Debug for DurableState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DurableState")
            .field("node", &self.node)
            .field("owner_grants", &self.owner_grants)
            .field("recovery_policy", &self.recovery_policy)
            .field("known_good", &self.known_good)
            .field("generation_watermark", &self.generation_watermark)
            .field("provisional", &self.provisional)
            .field("receipt", &self.receipt)
            .finish()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[allow(clippy::large_enum_variant)]
pub enum Recovery {
    None,
    Rollback { configuration: DurableConfig },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DurableError {
    BufferTooSmall,
    Malformed,
    NoValidSlot,
    UnsupportedVersion(u8),
    Capacity,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DurableLoadError {
    Blank,
    Corrupt,
    State(DurableError),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct JournalWrite {
    pub slot: Slot,
    pub sequence: u32,
    pub len: usize,
}

impl DurableState {
    pub fn new(
        node: NodeId,
        owner_grants: Vec<OwnerGrant, MAX_OWNER_GRANTS>,
        generation: ConfigGeneration,
        configuration: DurableConfig,
        recovery_policy: RecoveryPolicy,
        facts: &BoardRecoveryFacts,
    ) -> Result<Self, Refusal> {
        recovery::validate_policy_candidate(recovery_policy, &configuration, facts)?;
        let state = Self {
            node,
            owner_grants,
            recovery_policy,
            known_good: KnownGood {
                generation,
                configuration,
            },
            generation_watermark: generation,
            provisional: None,
            receipt: None,
        };
        state
            .validate_semantics()
            .map_err(|_| Refusal::InvalidArguments)?;
        Ok(state)
    }

    pub const fn node(&self) -> NodeId {
        self.node
    }

    pub const fn known_good(&self) -> &KnownGood {
        &self.known_good
    }

    pub const fn generation_watermark(&self) -> ConfigGeneration {
        self.generation_watermark
    }

    pub const fn provisional(&self) -> Option<&Provisional> {
        self.provisional.as_ref()
    }

    pub const fn receipt(&self) -> Option<&CachedReceipt> {
        self.receipt.as_ref()
    }

    pub fn owner_grants(&self) -> &[OwnerGrant] {
        &self.owner_grants
    }

    pub const fn recovery_policy(&self) -> RecoveryPolicy {
        self.recovery_policy
    }

    pub fn advance_verified_outer_counter(
        &mut self,
        controller: VerifiedController,
        counter: u64,
    ) -> Result<(), VerifiedCounterError> {
        let grant = self
            .owner_grants
            .iter_mut()
            .find(|grant| grant.controller == controller.0)
            .ok_or(VerifiedCounterError::UnknownController)?;
        if counter <= grant.accepted_outer_counter {
            return Err(VerifiedCounterError::NotMonotonic);
        }
        grant.accepted_outer_counter = counter;
        Ok(())
    }

    pub fn rollback(&mut self) -> Recovery {
        let Some(provisional) = self.provisional.take() else {
            return Recovery::None;
        };
        self.receipt = Some(CachedReceipt {
            controller: provisional.controller,
            semantic: provisional.semantic,
            body: ReceiptBody::Refused(Refusal::TransactionExpired),
        });
        Recovery::Rollback {
            configuration: self.known_good.configuration.clone(),
        }
    }

    pub fn expire(&mut self, now_ms: u64) -> Recovery {
        match self.provisional.as_ref() {
            Some(provisional) if now_ms >= provisional.deadline_ms => self.rollback(),
            _ => Recovery::None,
        }
    }

    pub fn recover_after_reboot(&mut self) -> Recovery {
        self.rollback()
    }

    pub fn permits_provisional_revert(&self, controller: VerifiedController) -> bool {
        self.permits_provisional_commit(controller.0)
    }
}
