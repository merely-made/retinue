use core::fmt;

use heapless::Vec as FixedVec;

use crate::hash::{ADDRESS_HASH_LEN, AddressHash};
use crate::identity::{Identity, PrivateIdentity, SIGNATURE_LEN};

pub const VERSION: u8 = 1;

pub const DOMAIN: &[u8] = b"retinue-command-v1";

pub const HEADER_LEN: usize = 1 + 1 + ADDRESS_HASH_LEN + ADDRESS_HASH_LEN + 8 + 1 + 2;

pub const MAX_PAYLOAD: usize = 256;

pub const MAX_COMMAND_LEN: usize = HEADER_LEN + MAX_PAYLOAD + SIGNATURE_LEN;

pub const COUNTER_WINDOW: u64 = 4096;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TargetClass {
    Node,
    Fleet,
}

impl TargetClass {
    const fn code(self) -> u8 {
        match self {
            Self::Node => 0,
            Self::Fleet => 1,
        }
    }

    const fn from_code(code: u8) -> Option<Self> {
        match code {
            0 => Some(Self::Node),
            1 => Some(Self::Fleet),
            _ => None,
        }
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct Command<'a> {
    pub key_id: AddressHash,
    pub class: TargetClass,
    pub target: AddressHash,
    pub counter: u64,
    pub opcode: u8,
    pub payload: &'a [u8],
}

impl fmt::Debug for Command<'_> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Command")
            .field("key_id", &self.key_id)
            .field("class", &self.class)
            .field("target", &self.target)
            .field("counter", &self.counter)
            .field("opcode", &self.opcode)
            .field("payload_len", &self.payload.len())
            .finish()
    }
}

impl<'a> Command<'a> {
    pub fn sign(&self, signer: &PrivateIdentity) -> Result<FixedVec<u8, MAX_COMMAND_LEN>, Refusal> {
        if self.payload.len() > MAX_PAYLOAD {
            return Err(Refusal::PayloadTooLong);
        }
        let mut out = FixedVec::new();
        let push = |out: &mut FixedVec<u8, MAX_COMMAND_LEN>, bytes: &[u8]| {
            out.extend_from_slice(bytes)
                .map_err(|_| Refusal::PayloadTooLong)
        };
        push(&mut out, &[VERSION, self.class.code()])?;
        push(&mut out, signer.hash().as_slice())?;
        push(&mut out, self.target.as_slice())?;
        push(&mut out, &self.counter.to_be_bytes())?;
        push(&mut out, &[self.opcode])?;
        push(&mut out, &(self.payload.len() as u16).to_be_bytes())?;
        push(&mut out, self.payload)?;

        let mut signed = FixedVec::<u8, { DOMAIN.len() + HEADER_LEN + MAX_PAYLOAD }>::new();
        signed
            .extend_from_slice(DOMAIN)
            .map_err(|_| Refusal::PayloadTooLong)?;
        signed
            .extend_from_slice(&out)
            .map_err(|_| Refusal::PayloadTooLong)?;
        let signature = signer.sign(&signed);
        push(&mut out, &signature)?;
        Ok(out)
    }

    fn parse(bytes: &'a [u8]) -> Result<(Self, &'a [u8], &'a [u8]), Refusal> {
        if bytes.len() < HEADER_LEN + SIGNATURE_LEN {
            return Err(Refusal::Malformed);
        }
        if bytes[0] != VERSION {
            return Err(Refusal::UnknownVersion);
        }
        let class = TargetClass::from_code(bytes[1]).ok_or(Refusal::Malformed)?;
        let key_id = AddressHash::from_slice(&bytes[2..]).ok_or(Refusal::Malformed)?;
        let target =
            AddressHash::from_slice(&bytes[2 + ADDRESS_HASH_LEN..]).ok_or(Refusal::Malformed)?;
        let at = 2 + ADDRESS_HASH_LEN * 2;
        let counter = u64::from_be_bytes(bytes[at..at + 8].try_into().expect("8 bytes"));
        let opcode = bytes[at + 8];
        let payload_len = usize::from(u16::from_be_bytes(
            bytes[at + 9..at + 11].try_into().expect("2 bytes"),
        ));
        if payload_len > MAX_PAYLOAD {
            return Err(Refusal::PayloadTooLong);
        }
        if bytes.len() != HEADER_LEN + payload_len + SIGNATURE_LEN {
            return Err(Refusal::Malformed);
        }
        let payload = &bytes[HEADER_LEN..HEADER_LEN + payload_len];
        let (envelope, signature) = bytes.split_at(HEADER_LEN + payload_len);
        Ok((
            Self {
                key_id,
                class,
                target,
                counter,
                opcode,
                payload,
            },
            envelope,
            signature,
        ))
    }
}

pub struct VerifiedCommand<'a> {
    command: Command<'a>,
}

impl fmt::Debug for VerifiedCommand<'_> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("VerifiedCommand")
            .field("key_id", &self.key_id())
            .field("class", &self.class())
            .field("target", &self.target())
            .field("counter", &self.counter())
            .field("opcode", &self.opcode())
            .field("payload_len", &self.payload().len())
            .finish()
    }
}

impl<'a> VerifiedCommand<'a> {
    pub const fn key_id(&self) -> AddressHash {
        self.command.key_id
    }

    pub const fn class(&self) -> TargetClass {
        self.command.class
    }

    pub const fn target(&self) -> AddressHash {
        self.command.target
    }

    pub const fn counter(&self) -> u64 {
        self.command.counter
    }

    pub const fn opcode(&self) -> u8 {
        self.command.opcode
    }

    pub const fn payload(&self) -> &'a [u8] {
        self.command.payload
    }

    pub const fn as_command(&self) -> &Command<'a> {
        &self.command
    }

    fn into_command(self) -> Command<'a> {
        self.command
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    Malformed,
    UnknownVersion,
    PayloadTooLong,
    UnknownKey,
    WrongTarget,
    CounterReplayed,
    CounterTooFar,
    BadSignature,
    AllowlistFull,
}

#[derive(Debug, Clone, Copy)]
pub struct Operator {
    pub key_id: AddressHash,
    pub identity: Identity,
    pub counter: u64,
}

pub struct Verifier<const N: usize> {
    node: AddressHash,
    fleet: Option<AddressHash>,
    operators: FixedVec<Operator, N>,
    refusals: u32,
    accepted: u32,
}

impl<const N: usize> Verifier<N> {
    pub fn new(node: AddressHash) -> Self {
        Self {
            node,
            fleet: None,
            operators: FixedVec::new(),
            refusals: 0,
            accepted: 0,
        }
    }

    pub fn join_fleet(&mut self, fleet: AddressHash) {
        self.fleet = Some(fleet);
    }

    pub fn authorize(&mut self, identity: Identity) -> Result<(), Refusal> {
        let key_id = identity.hash();
        if self.operators.iter().any(|op| op.key_id == key_id) {
            return Ok(());
        }
        self.operators
            .push(Operator {
                key_id,
                identity,
                counter: 0,
            })
            .map_err(|_| Refusal::AllowlistFull)
    }

    pub fn revoke(&mut self, key_id: AddressHash) -> bool {
        let Some(at) = self.operators.iter().position(|op| op.key_id == key_id) else {
            return false;
        };
        self.operators.swap_remove(at);
        true
    }

    pub fn ledger(&self) -> impl Iterator<Item = &Operator> {
        self.operators.iter()
    }

    pub fn restore(&mut self, key_id: AddressHash, counter: u64) -> bool {
        let Some(op) = self.operators.iter_mut().find(|op| op.key_id == key_id) else {
            return false;
        };
        op.counter = op.counter.max(counter);
        true
    }

    pub fn refusals(&self) -> u32 {
        self.refusals
    }

    pub fn accepted(&self) -> u32 {
        self.accepted
    }

    pub fn verify<'a>(&mut self, bytes: &'a [u8]) -> Result<VerifiedCommand<'a>, Refusal> {
        match self.check(bytes) {
            Ok(command) => {
                self.accepted = self.accepted.saturating_add(1);
                Ok(VerifiedCommand { command })
            }
            Err(refusal) => {
                self.refusals = self.refusals.saturating_add(1);
                Err(refusal)
            }
        }
    }

    pub fn accept<'a>(&mut self, bytes: &'a [u8]) -> Result<Command<'a>, Refusal> {
        self.verify(bytes).map(VerifiedCommand::into_command)
    }

    fn check<'a>(&mut self, bytes: &'a [u8]) -> Result<Command<'a>, Refusal> {
        let (command, envelope, signature) = Command::parse(bytes)?;

        let expected = match command.class {
            TargetClass::Node => self.node,
            TargetClass::Fleet => self.fleet.ok_or(Refusal::WrongTarget)?,
        };
        if command.target != expected {
            return Err(Refusal::WrongTarget);
        }

        let operator = self
            .operators
            .iter()
            .position(|op| op.key_id == command.key_id)
            .ok_or(Refusal::UnknownKey)?;
        let last = self.operators[operator].counter;
        if command.counter <= last {
            return Err(Refusal::CounterReplayed);
        }
        if command.counter - last > COUNTER_WINDOW {
            return Err(Refusal::CounterTooFar);
        }

        let signature: [u8; SIGNATURE_LEN] =
            signature.try_into().map_err(|_| Refusal::Malformed)?;
        let mut signed = FixedVec::<u8, { DOMAIN.len() + HEADER_LEN + MAX_PAYLOAD }>::new();
        signed
            .extend_from_slice(DOMAIN)
            .map_err(|_| Refusal::Malformed)?;
        signed
            .extend_from_slice(envelope)
            .map_err(|_| Refusal::Malformed)?;
        if !self.operators[operator]
            .identity
            .verify(&signed, &signature)
        {
            return Err(Refusal::BadSignature);
        }

        self.operators[operator].counter = command.counter;
        Ok(command)
    }
}
