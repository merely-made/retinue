pub const BODY_MAGIC: [u8; 4] = *b"RHR0";

pub const BODY_VERSION: u16 = 1;

pub const BODY_LEN: usize = 12;

pub const TIMEBASE_MAX: u64 = (1_u64 << 40) - 1;

pub const DEFAULT_LEASE: u64 = 65_536;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReservationState {
    Uncommissioned,
    ReservedThrough(u64),
}

impl ReservationState {
    pub const fn uncommissioned() -> Self {
        Self::Uncommissioned
    }

    pub const fn reserved_through(through: u64) -> Result<Self, CeilingError> {
        if through > TIMEBASE_MAX {
            return Err(CeilingError::OutOfRange);
        }
        Ok(Self::ReservedThrough(through))
    }

    pub fn decode(body: Option<&[u8]>) -> Result<Self, DecodeError> {
        let Some(body) = body else {
            return Ok(Self::Uncommissioned);
        };
        if body.len() != BODY_LEN {
            return Err(DecodeError::BadLength {
                expected: BODY_LEN,
                actual: body.len(),
            });
        }
        if body.iter().all(|byte| *byte == 0xFF) {
            return Err(DecodeError::ErasedBody);
        }
        if body[..4] != BODY_MAGIC {
            return Err(DecodeError::BadMagic);
        }

        let version = u16::from_le_bytes([body[4], body[5]]);
        if version != BODY_VERSION {
            return Err(DecodeError::UnsupportedVersion(version));
        }
        if body[6] != 0 {
            return Err(DecodeError::ReservedByte(body[6]));
        }

        let through = ((body[7] as u64) << 32)
            | ((body[8] as u64) << 24)
            | ((body[9] as u64) << 16)
            | ((body[10] as u64) << 8)
            | body[11] as u64;
        Self::reserved_through(through).map_err(|_| DecodeError::OutOfRange)
    }

    pub const fn through(self) -> Option<u64> {
        match self {
            Self::Uncommissioned => None,
            Self::ReservedThrough(through) => Some(through),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CeilingError {
    OutOfRange,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DecodeError {
    BadLength { expected: usize, actual: usize },
    ErasedBody,
    BadMagic,
    UnsupportedVersion(u16),
    ReservedByte(u8),
    OutOfRange,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlanError {
    ZeroLease,
    Exhausted,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReservationPlan {
    floor: u64,
    reserved_through: u64,
}

impl ReservationPlan {
    pub const fn for_boot(prior: ReservationState, lease: u64) -> Result<Self, PlanError> {
        if lease == 0 {
            return Err(PlanError::ZeroLease);
        }
        let floor = match prior {
            ReservationState::Uncommissioned => 0,
            ReservationState::ReservedThrough(through) => through,
        };
        let Some(reserved_through) = floor.checked_add(lease) else {
            return Err(PlanError::Exhausted);
        };
        if reserved_through > TIMEBASE_MAX {
            return Err(PlanError::Exhausted);
        }
        Ok(Self {
            floor,
            reserved_through,
        })
    }

    pub const fn with_default_lease(prior: ReservationState) -> Result<Self, PlanError> {
        Self::for_boot(prior, DEFAULT_LEASE)
    }

    pub const fn floor(&self) -> u64 {
        self.floor
    }

    pub const fn reserved_through(&self) -> u64 {
        self.reserved_through
    }

    pub const fn encoded_body(&self) -> [u8; BODY_LEN] {
        let through = self.reserved_through.to_be_bytes();
        [
            BODY_MAGIC[0],
            BODY_MAGIC[1],
            BODY_MAGIC[2],
            BODY_MAGIC[3],
            BODY_VERSION as u8,
            (BODY_VERSION >> 8) as u8,
            0,
            through[3],
            through[4],
            through[5],
            through[6],
            through[7],
        ]
    }

    pub const fn verify_readback(
        &self,
        readback: ReservationState,
    ) -> Result<ActiveLease, VerifyError> {
        match readback {
            ReservationState::Uncommissioned => Err(VerifyError::Missing),
            ReservationState::ReservedThrough(found) if found != self.reserved_through => {
                Err(VerifyError::CeilingMismatch {
                    expected: self.reserved_through,
                    found,
                })
            }
            ReservationState::ReservedThrough(_) => Ok(ActiveLease {
                floor: self.floor,
                reserved_through: self.reserved_through,
            }),
        }
    }

    pub fn verify_body(&self, body: Option<&[u8]>) -> Result<ActiveLease, VerifyBodyError> {
        let state = ReservationState::decode(body).map_err(VerifyBodyError::Malformed)?;
        self.verify_readback(state)
            .map_err(VerifyBodyError::Mismatch)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ActiveLease {
    floor: u64,
    reserved_through: u64,
}

impl ActiveLease {
    pub const fn floor(&self) -> u64 {
        self.floor
    }

    pub const fn reserved_through(&self) -> u64 {
        self.reserved_through
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VerifyError {
    Missing,
    CeilingMismatch { expected: u64, found: u64 },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VerifyBodyError {
    Malformed(DecodeError),
    Mismatch(VerifyError),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_proven_blank_outer_pair_is_uncommissioned() {
        assert_eq!(
            ReservationState::decode(None),
            Ok(ReservationState::Uncommissioned)
        );
        assert_eq!(
            ReservationState::decode(Some(&[0xFF; BODY_LEN])),
            Err(DecodeError::ErasedBody)
        );
    }

    #[test]
    fn valid_body_preserves_the_big_endian_u40_ceiling() {
        let plan = ReservationPlan::for_boot(ReservationState::Uncommissioned, 0x01_02_03_04_05)
            .expect("representable lease");
        let body = plan.encoded_body();

        assert_eq!(&body[7..], &[0x01, 0x02, 0x03, 0x04, 0x05]);
        assert_eq!(
            ReservationState::decode(Some(&body)),
            Ok(ReservationState::ReservedThrough(0x01_02_03_04_05))
        );
    }

    #[test]
    fn a_nonblank_body_with_wrong_magic_is_not_a_new_board() {
        let mut body = ReservationPlan::with_default_lease(ReservationState::Uncommissioned)
            .unwrap()
            .encoded_body();
        body[0] ^= 0xFF;
        assert_eq!(
            ReservationState::decode(Some(&body)),
            Err(DecodeError::BadMagic)
        );
    }

    #[test]
    fn a_future_version_is_refused() {
        let mut body = ReservationPlan::with_default_lease(ReservationState::Uncommissioned)
            .unwrap()
            .encoded_body();
        body[4..6].copy_from_slice(&2_u16.to_le_bytes());
        assert_eq!(
            ReservationState::decode(Some(&body)),
            Err(DecodeError::UnsupportedVersion(2))
        );
    }

    #[test]
    fn nonzero_reserved_byte_is_refused() {
        let mut body = ReservationPlan::with_default_lease(ReservationState::Uncommissioned)
            .unwrap()
            .encoded_body();
        body[6] = 1;
        assert_eq!(
            ReservationState::decode(Some(&body)),
            Err(DecodeError::ReservedByte(1))
        );
    }

    #[test]
    fn body_length_is_part_of_the_format() {
        assert_eq!(
            ReservationState::decode(Some(&[])),
            Err(DecodeError::BadLength {
                expected: BODY_LEN,
                actual: 0,
            })
        );
    }

    #[test]
    fn checked_constructor_rejects_values_outside_u40() {
        assert_eq!(
            ReservationState::reserved_through(TIMEBASE_MAX + 1),
            Err(CeilingError::OutOfRange)
        );
    }

    #[test]
    fn first_commission_reserves_default_lease_above_zero() {
        let plan = ReservationPlan::with_default_lease(ReservationState::Uncommissioned).unwrap();
        assert_eq!(plan.floor(), 0);
        assert_eq!(plan.reserved_through(), DEFAULT_LEASE);
    }

    #[test]
    fn next_boot_starts_above_the_old_durable_ceiling() {
        let prior = ReservationState::reserved_through(42).unwrap();
        let plan = ReservationPlan::for_boot(prior, 9).unwrap();
        assert_eq!(plan.floor(), 42);
        assert_eq!(plan.reserved_through(), 51);
    }

    #[test]
    fn zero_lease_and_u40_exhaustion_fail_closed() {
        assert_eq!(
            ReservationPlan::for_boot(ReservationState::Uncommissioned, 0),
            Err(PlanError::ZeroLease)
        );
        assert_eq!(
            ReservationPlan::for_boot(ReservationState::ReservedThrough(TIMEBASE_MAX), 1),
            Err(PlanError::Exhausted)
        );
        assert_eq!(
            ReservationPlan::for_boot(ReservationState::ReservedThrough(TIMEBASE_MAX - 1), 2),
            Err(PlanError::Exhausted)
        );
    }

    #[test]
    fn planned_lease_requires_exact_readback() {
        let plan = ReservationPlan::for_boot(ReservationState::ReservedThrough(10), 5).unwrap();
        let body = plan.encoded_body();
        let active = plan
            .verify_body(Some(&body))
            .expect("exact durable readback");
        assert_eq!(active.floor(), 10);
        assert_eq!(active.reserved_through(), 15);

        assert_eq!(
            plan.verify_readback(ReservationState::Uncommissioned),
            Err(VerifyError::Missing)
        );
        assert_eq!(
            plan.verify_readback(ReservationState::ReservedThrough(14)),
            Err(VerifyError::CeilingMismatch {
                expected: 15,
                found: 14,
            })
        );
    }

    #[test]
    fn malformed_readback_cannot_become_a_lease() {
        let plan = ReservationPlan::with_default_lease(ReservationState::Uncommissioned).unwrap();
        let mut body = plan.encoded_body();
        body[6] = 4;
        assert_eq!(
            plan.verify_body(Some(&body)),
            Err(VerifyBodyError::Malformed(DecodeError::ReservedByte(4)))
        );
    }
}
