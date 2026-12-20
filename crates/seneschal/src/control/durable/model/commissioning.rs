use heapless::Vec;

use crate::control::{
    PublicConfigurationError, RETINUE_PUBLIC_IDENTITY_LEN, validate_retinue_public_identity,
};

use super::{
    BoardRecoveryFacts, ConfigGeneration, ControllerRole, DurableConfig, DurableError,
    DurableLoadError, DurableState, JournalWrite, MAX_DURABLE_BODY, NodeId, OwnerGrant,
    PublicConfigurationV1, RecoveryPolicy, RecoveryPolicyError, Refusal, encode_durable, load,
    next_record,
};

pub const OWNER_CLAIM_LEN: usize =
    RETINUE_PUBLIC_IDENTITY_LEN + crate::control::PUBLIC_CONFIGURATION_V1_LEN + 4;

#[derive(Clone, PartialEq, Eq)]
pub struct OwnerClaim {
    owner_public_identity: [u8; RETINUE_PUBLIC_IDENTITY_LEN],
    public_configuration: PublicConfigurationV1,
    recovery_policy: RecoveryPolicy,
}

impl core::fmt::Debug for OwnerClaim {
    fn fmt(&self, formatter: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        formatter
            .debug_struct("OwnerClaim")
            .field("owner_public_identity", &"[redacted]")
            .field("public_configuration", &self.public_configuration)
            .field("recovery_policy", &self.recovery_policy)
            .finish()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OwnerClaimError {
    PublicIdentityLength,
    InvalidPublicIdentity,
    PublicConfiguration(PublicConfigurationError),
    RecoveryPolicy(RecoveryPolicyError),
    UnsatisfiedRecoveryPolicy,
    UnsafeBoardRecoveryFacts,
    DurableInvariant,
}

impl OwnerClaim {
    pub fn new(
        owner_public_identity: &[u8],
        public_configuration: PublicConfigurationV1,
        recovery_policy: RecoveryPolicy,
    ) -> Result<Self, OwnerClaimError> {
        let owner_public_identity: [u8; RETINUE_PUBLIC_IDENTITY_LEN] = owner_public_identity
            .try_into()
            .map_err(|_| OwnerClaimError::PublicIdentityLength)?;
        validate_retinue_public_identity(&owner_public_identity)
            .map_err(|_| OwnerClaimError::InvalidPublicIdentity)?;
        public_configuration
            .validate()
            .map_err(OwnerClaimError::PublicConfiguration)?;
        recovery_policy
            .validate()
            .map_err(OwnerClaimError::RecoveryPolicy)?;
        let configuration = DurableConfig {
            public: public_configuration,
            sealed_credentials: Vec::new(),
        };
        if !recovery_policy.configuration_satisfies(&configuration) {
            return Err(OwnerClaimError::UnsatisfiedRecoveryPolicy);
        }
        Ok(Self {
            owner_public_identity,
            public_configuration,
            recovery_policy,
        })
    }

    pub const fn owner_public_identity(&self) -> &[u8; RETINUE_PUBLIC_IDENTITY_LEN] {
        &self.owner_public_identity
    }

    pub const fn public_configuration(&self) -> PublicConfigurationV1 {
        self.public_configuration
    }

    pub const fn recovery_policy(&self) -> RecoveryPolicy {
        self.recovery_policy
    }

    pub fn encode_canonical(&self, out: &mut [u8; OWNER_CLAIM_LEN]) {
        out[..RETINUE_PUBLIC_IDENTITY_LEN].copy_from_slice(&self.owner_public_identity);
        let configuration = self.public_configuration.encode();
        let config_end = RETINUE_PUBLIC_IDENTITY_LEN + configuration.len();
        out[RETINUE_PUBLIC_IDENTITY_LEN..config_end].copy_from_slice(&configuration);
        let (physical, remote) = self.recovery_policy.encode_parts();
        out[config_end..].copy_from_slice(&[physical.0, physical.1, remote.0, remote.1]);
    }

    pub fn decode_canonical(bytes: &[u8]) -> Result<Self, OwnerClaimError> {
        if bytes.len() != OWNER_CLAIM_LEN {
            return Err(OwnerClaimError::PublicIdentityLength);
        }
        let identity = &bytes[..RETINUE_PUBLIC_IDENTITY_LEN];
        let config_end = RETINUE_PUBLIC_IDENTITY_LEN + crate::control::PUBLIC_CONFIGURATION_V1_LEN;
        let configuration =
            PublicConfigurationV1::decode(&bytes[RETINUE_PUBLIC_IDENTITY_LEN..config_end])
                .map_err(OwnerClaimError::PublicConfiguration)?;
        let policy = RecoveryPolicy::decode_canonical(&bytes[config_end..])
            .map_err(OwnerClaimError::RecoveryPolicy)?;
        Self::new(identity, configuration, policy)
    }
}

impl DurableState {
    pub fn from_owner_claim(
        node: NodeId,
        claim: OwnerClaim,
        facts: &BoardRecoveryFacts,
    ) -> Result<Self, OwnerClaimError> {
        let grant =
            OwnerGrant::from_public_identity(claim.owner_public_identity, ControllerRole::Owner);
        Self::new(
            node,
            Vec::from_slice(&[grant]).map_err(|_| OwnerClaimError::DurableInvariant)?,
            ConfigGeneration(0),
            DurableConfig {
                public: claim.public_configuration,
                sealed_credentials: Vec::new(),
            },
            claim.recovery_policy,
            facts,
        )
        .map_err(|error| match error {
            Refusal::UnsafeRecoveryPath => OwnerClaimError::UnsafeBoardRecoveryFacts,
            _ => OwnerClaimError::DurableInvariant,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FirstWriteError {
    Durable(DurableError),
    WrongNode,
    UnsafeBoardRecoveryFacts,
    OwnerGrantCount,
    InitialOwnerRequired,
    OuterCounterNotZero,
    MutationSequenceNotZero,
    GenerationNotZero,
    WatermarkNotZero,
    SealedCredentialsPresent,
    ProvisionalPresent,
    CachedReceiptPresent,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FirstWriteLoadError {
    Blank,
    Corrupt(FirstWriteError),
}

#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, PartialEq, Eq)]
enum FirstWritePair {
    Blank,
    Pending(DurableState),
    Corrupt,
}

#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, PartialEq, Eq)]
enum ControlPair {
    Valid(DurableState),
    Blank,
    Corrupt,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FirstWriteBoot {
    ControlPresent(DurableState),
    BlankUncommissioned,
    FirstWritePending(DurableState),
    Fault,
}

pub fn validate_first_write_state(state: &DurableState) -> Result<(), FirstWriteError> {
    state
        .validate_semantics()
        .map_err(FirstWriteError::Durable)?;
    if state.owner_grants().len() != 1 {
        return Err(FirstWriteError::OwnerGrantCount);
    }
    let grant = &state.owner_grants()[0];
    if grant.role() != ControllerRole::Owner {
        return Err(FirstWriteError::InitialOwnerRequired);
    }
    if grant.accepted_outer_counter() != 0 {
        return Err(FirstWriteError::OuterCounterNotZero);
    }
    if grant.accepted_mutation_sequence() != 0 {
        return Err(FirstWriteError::MutationSequenceNotZero);
    }
    if state.known_good().generation != ConfigGeneration(0) {
        return Err(FirstWriteError::GenerationNotZero);
    }
    if state.generation_watermark() != ConfigGeneration(0) {
        return Err(FirstWriteError::WatermarkNotZero);
    }
    if !state
        .known_good()
        .configuration
        .sealed_credentials
        .is_empty()
    {
        return Err(FirstWriteError::SealedCredentialsPresent);
    }
    if state.provisional().is_some() {
        return Err(FirstWriteError::ProvisionalPresent);
    }
    if state.receipt().is_some() {
        return Err(FirstWriteError::CachedReceiptPresent);
    }
    Ok(())
}

pub fn validate_resumable_first_write_state(
    state: &DurableState,
    expected_node: NodeId,
    facts: &BoardRecoveryFacts,
) -> Result<(), FirstWriteError> {
    validate_first_write_state(state)?;
    if state.node() != expected_node {
        return Err(FirstWriteError::WrongNode);
    }
    state
        .validate_recovery_facts(facts)
        .map_err(|_| FirstWriteError::UnsafeBoardRecoveryFacts)
}

pub fn encode_first_write_state(
    state: &DurableState,
    expected_node: NodeId,
    facts: &BoardRecoveryFacts,
    out: &mut [u8],
) -> Result<usize, FirstWriteError> {
    validate_resumable_first_write_state(state, expected_node, facts)?;
    encode_durable(state, out).map_err(FirstWriteError::Durable)
}

pub fn next_first_write_record(
    a: &[u8],
    b: &[u8],
    state: &DurableState,
    expected_node: NodeId,
    facts: &BoardRecoveryFacts,
    body_scratch: &mut [u8; MAX_DURABLE_BODY],
    page_out: &mut [u8],
) -> Result<JournalWrite, FirstWriteError> {
    validate_resumable_first_write_state(state, expected_node, facts)?;
    next_record(a, b, state, body_scratch, page_out).map_err(FirstWriteError::Durable)
}

pub fn load_first_write_state(
    a: &[u8],
    b: &[u8],
    expected_node: NodeId,
    facts: &BoardRecoveryFacts,
) -> Result<DurableState, FirstWriteLoadError> {
    match load(a, b) {
        Ok(state) => validate_resumable_first_write_state(&state, expected_node, facts)
            .map(|()| state)
            .map_err(FirstWriteLoadError::Corrupt),
        Err(DurableLoadError::Blank) => Err(FirstWriteLoadError::Blank),
        Err(DurableLoadError::Corrupt) => Err(FirstWriteLoadError::Corrupt(
            FirstWriteError::Durable(DurableError::Malformed),
        )),
        Err(DurableLoadError::State(error)) => Err(FirstWriteLoadError::Corrupt(
            FirstWriteError::Durable(error),
        )),
    }
}

fn classify_first_write_pair(
    a: &[u8],
    b: &[u8],
    expected_node: NodeId,
    facts: &BoardRecoveryFacts,
) -> FirstWritePair {
    match load_first_write_state(a, b, expected_node, facts) {
        Ok(state) => FirstWritePair::Pending(state),
        Err(FirstWriteLoadError::Blank) => FirstWritePair::Blank,
        Err(FirstWriteLoadError::Corrupt(_)) => FirstWritePair::Corrupt,
    }
}

fn classify_control_pair(a: &[u8], b: &[u8]) -> ControlPair {
    match load(a, b) {
        Ok(state) => ControlPair::Valid(state),
        Err(DurableLoadError::Blank) => ControlPair::Blank,
        Err(DurableLoadError::Corrupt | DurableLoadError::State(_)) => ControlPair::Corrupt,
    }
}

pub fn arbitrate_first_write(
    control_a: &[u8],
    control_b: &[u8],
    pending_a: &[u8],
    pending_b: &[u8],
    expected_node: NodeId,
    facts: &BoardRecoveryFacts,
) -> FirstWriteBoot {
    arbitrate_classified_first_write(
        classify_control_pair(control_a, control_b),
        classify_first_write_pair(pending_a, pending_b, expected_node, facts),
    )
}

fn arbitrate_classified_first_write(
    control: ControlPair,
    pending: FirstWritePair,
) -> FirstWriteBoot {
    match control {
        ControlPair::Valid(state) => FirstWriteBoot::ControlPresent(state),
        ControlPair::Blank => match pending {
            FirstWritePair::Blank => FirstWriteBoot::BlankUncommissioned,
            FirstWritePair::Pending(state) => FirstWriteBoot::FirstWritePending(state),
            FirstWritePair::Corrupt => FirstWriteBoot::Fault,
        },
        ControlPair::Corrupt => match pending {
            FirstWritePair::Pending(state) => FirstWriteBoot::FirstWritePending(state),
            FirstWritePair::Blank | FirstWritePair::Corrupt => FirstWriteBoot::Fault,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::control::{
        ManagementCarrier, ManagementCarrierSet, PublicConfigurationV1, RecoveryClause,
        RecoveryPathFacts, ReticulumTransportPolicy,
    };
    use crate::region::Region;
    use ed25519_dalek::SigningKey;

    fn facts() -> BoardRecoveryFacts {
        BoardRecoveryFacts::new(
            Vec::from_slice(&[
                RecoveryPathFacts::new(ManagementCarrier::Usb, true, false, false).unwrap(),
            ])
            .unwrap(),
        )
        .unwrap()
    }

    fn initial_state() -> DurableState {
        let mut identity = [0x51; 64];
        identity[32..].copy_from_slice(
            SigningKey::from_bytes(&[0x51; 32])
                .verifying_key()
                .as_bytes(),
        );
        let public = PublicConfigurationV1::new(
            Region::Us915,
            selvage::PhyProfile::meshtastic_long_fast(906_875_000),
            ReticulumTransportPolicy::new(false, false, 0).unwrap(),
            ManagementCarrierSet::from_mask(1 << ManagementCarrier::Usb as u8).unwrap(),
        )
        .unwrap();
        let policy = RecoveryPolicy::new(
            RecoveryClause::new(
                ManagementCarrierSet::from_mask(1 << ManagementCarrier::Usb as u8).unwrap(),
                1,
            )
            .unwrap(),
            RecoveryClause::disabled(),
        )
        .unwrap();
        DurableState::from_owner_claim(
            NodeId([0x51; 16]),
            OwnerClaim::new(&identity, public, policy).unwrap(),
            &facts(),
        )
        .unwrap()
    }

    #[test]
    fn staged_state_rejects_a_tampered_replay_counter() {
        let mut state = initial_state();
        state.owner_grants[0].accepted_outer_counter = 1;
        assert_eq!(
            validate_first_write_state(&state),
            Err(FirstWriteError::OuterCounterNotZero)
        );
    }
}
