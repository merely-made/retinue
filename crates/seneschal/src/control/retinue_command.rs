use core::fmt;

use retinue::{
    command::{HEADER_LEN, MAX_COMMAND_LEN, TargetClass, VerifiedCommand, Verifier},
    hash::AddressHash,
    identity::{Identity, SIGNATURE_LEN},
};

use super::{
    COMMAND_OPCODE, ControllerId, ControllerRole, DecodeError, DurableState, EncodeError,
    MAX_OWNER_GRANTS, MAX_RESPONSE_LEN, NodeId, OwnerGrant, Request, Response, VerifiedController,
    decode_request, decode_response, encode_response,
};

pub type ControlVerifier = Verifier<MAX_OWNER_GRANTS>;

pub const CONTROL_COMMAND_FRAME_TAG: u8 = 0x56;
pub const CONTROL_RESPONSE_FRAME_TAG: u8 = 0x52;
pub const MIN_CONTROL_COMMAND_FRAME_LEN: usize = 1 + HEADER_LEN + SIGNATURE_LEN;
pub const MAX_CONTROL_COMMAND_FRAME_LEN: usize = 1 + MAX_COMMAND_LEN;
pub const MAX_CONTROL_RESPONSE_FRAME_LEN: usize = 1 + MAX_RESPONSE_LEN;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ControlFrameError {
    Length { found: usize },
    UnexpectedFrameTag(u8),
    Encode(EncodeError),
    Decode(DecodeError),
}

pub fn encode_command_frame(command: &[u8], out: &mut [u8]) -> Result<usize, ControlFrameError> {
    let length = 1 + command.len();
    if command.len() + 1 < MIN_CONTROL_COMMAND_FRAME_LEN
        || length > MAX_CONTROL_COMMAND_FRAME_LEN
        || out.len() < length
    {
        return Err(ControlFrameError::Length { found: length });
    }
    out[0] = CONTROL_COMMAND_FRAME_TAG;
    out[1..length].copy_from_slice(command);
    Ok(length)
}

pub fn decode_command_frame(frame: &[u8]) -> Result<&[u8], ControlFrameError> {
    if frame.len() < MIN_CONTROL_COMMAND_FRAME_LEN || frame.len() > MAX_CONTROL_COMMAND_FRAME_LEN {
        return Err(ControlFrameError::Length { found: frame.len() });
    }
    if frame[0] != CONTROL_COMMAND_FRAME_TAG {
        return Err(ControlFrameError::UnexpectedFrameTag(frame[0]));
    }
    Ok(&frame[1..])
}

pub fn encode_response_frame(
    response: &Response,
    out: &mut [u8],
) -> Result<usize, ControlFrameError> {
    if out.len() < MAX_CONTROL_RESPONSE_FRAME_LEN {
        return Err(ControlFrameError::Length { found: out.len() });
    }
    out[0] = CONTROL_RESPONSE_FRAME_TAG;
    let length = encode_response(response, &mut out[1..]).map_err(ControlFrameError::Encode)?;
    Ok(1 + length)
}

pub fn decode_response_frame(frame: &[u8]) -> Result<Response, ControlFrameError> {
    if frame.len() < 2 || frame.len() > MAX_CONTROL_RESPONSE_FRAME_LEN {
        return Err(ControlFrameError::Length { found: frame.len() });
    }
    if frame[0] != CONTROL_RESPONSE_FRAME_TAG {
        return Err(ControlFrameError::UnexpectedFrameTag(frame[0]));
    }
    decode_response(&frame[1..]).map_err(ControlFrameError::Decode)
}

impl VerifiedController {
    pub const fn from_verified_command(command: &VerifiedCommand<'_>) -> Self {
        Self::from_verified_key(ControllerId(*command.key_id().as_bytes()))
    }
}

impl OwnerGrant {
    pub fn from_retinue_identity(identity: &Identity, role: ControllerRole) -> Self {
        Self::from_public_identity(identity.to_public_bytes(), role)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VerifierRestoreError {
    InvalidIdentity,
    ControllerMismatch,
    DuplicateController,
    MissingOwner,
    Capacity,
}

pub fn restore_control_verifier(
    state: &DurableState,
) -> Result<ControlVerifier, VerifierRestoreError> {
    restore_verifier(state)
}

pub fn restore_verifier<const N: usize>(
    state: &DurableState,
) -> Result<Verifier<N>, VerifierRestoreError> {
    let mut verifier = Verifier::new(AddressHash::from_bytes(state.node().0));
    let mut has_owner = false;
    for (index, grant) in state.owner_grants().iter().enumerate() {
        let identity = Identity::from_public_bytes(grant.retinue_public_identity())
            .map_err(|_| VerifierRestoreError::InvalidIdentity)?;
        if ControllerId(*identity.hash().as_bytes()) != grant.controller() {
            return Err(VerifierRestoreError::ControllerMismatch);
        }
        if state.owner_grants()[..index]
            .iter()
            .any(|prior| prior.controller() == grant.controller())
        {
            return Err(VerifierRestoreError::DuplicateController);
        }
        has_owner |= grant.role() == ControllerRole::Owner;
        verifier
            .authorize(identity)
            .map_err(|_| VerifierRestoreError::Capacity)?;
        if !verifier.restore(identity.hash(), grant.accepted_outer_counter()) {
            return Err(VerifierRestoreError::ControllerMismatch);
        }
    }
    if !has_owner {
        return Err(VerifierRestoreError::MissingOwner);
    }
    Ok(verifier)
}

pub struct InboundControl {
    node: NodeId,
    controller: VerifiedController,
    counter: u64,
    request: Request,
}

impl fmt::Debug for InboundControl {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("InboundControl")
            .field("node", &self.node)
            .field("controller", &self.controller_id())
            .field("counter", &self.counter)
            .field("transaction", &self.request.transaction)
            .field("expected_generation", &self.request.expected_generation)
            .field("operation", &self.request.operation)
            .field("arguments_len", &self.request.arguments.len())
            .finish()
    }
}

impl InboundControl {
    pub const fn node(&self) -> NodeId {
        self.node
    }

    pub const fn controller_id(&self) -> ControllerId {
        self.controller.0
    }

    pub const fn verified_controller(&self) -> VerifiedController {
        self.controller
    }

    pub const fn counter(&self) -> u64 {
        self.counter
    }

    pub const fn request(&self) -> &Request {
        &self.request
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InboundControlError {
    NonNodeTarget,
    WrongOpcode(u8),
    InvalidRequest(DecodeError),
}

pub fn decode_verified_command(
    command: &VerifiedCommand<'_>,
) -> Result<InboundControl, InboundControlError> {
    if command.class() != TargetClass::Node {
        return Err(InboundControlError::NonNodeTarget);
    }
    if command.opcode() != COMMAND_OPCODE {
        return Err(InboundControlError::WrongOpcode(command.opcode()));
    }
    let request = decode_request(command.payload()).map_err(InboundControlError::InvalidRequest)?;
    let node = NodeId(*command.target().as_bytes());
    Ok(InboundControl {
        node,
        controller: VerifiedController::from_verified_command(command),
        counter: command.counter(),
        request,
    })
}
