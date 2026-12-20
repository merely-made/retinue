use embedded_storage::nor_flash::{NorFlash, ReadNorFlash};
use esp_hal::peripherals::{ADC1, FLASH, RNG};
use esp_hal::rng::{Trng, TrngSource};
use esp_storage::FlashStorage;
use radio_hand::announce_reservation::{
    ActiveLease, DecodeError as ReservationDecodeError, PlanError as ReservationPlanError,
    ReservationPlan, ReservationState, VerifyBodyError,
};
use radio_hand::executive::{BoardStore, StoreFault};
use radio_hand::settings::{self, Settings};
use radio_hand::store::{self, HEADER_LEN, Slot, SlotError};

pub(crate) const STORE_ORIGIN: u32 = 0x3F_0000;

pub(crate) const ANNOUNCE_RESERVATION_ORIGIN: u32 = 0x3F_2000;

pub(crate) const PACKET_RESERVATION_ORIGIN: u32 = 0x3F_8000;

pub(crate) const SECTOR: u32 = 4096;

const _: () = assert!(
    STORE_ORIGIN % SECTOR == 0,
    "the settings pair must begin on an ESP flash-sector boundary"
);
const _: () = assert!(PACKET_RESERVATION_ORIGIN % SECTOR == 0);
const _: () = assert!(
    PACKET_RESERVATION_ORIGIN == crate::commissioning_store::PENDING_SLOT_B_ORIGIN + SECTOR
);
const _: () = assert!(PACKET_RESERVATION_ORIGIN + 2 * SECTOR <= 0x40_0000);
const _: () = assert!(
    ANNOUNCE_RESERVATION_ORIGIN % SECTOR == 0,
    "the announce-reservation pair must begin on an ESP flash-sector boundary"
);

const ANNOUNCE_RESERVATION_SLOT_READ_LEN: usize =
    HEADER_LEN + radio_hand::announce_reservation::BODY_LEN + 16;

const SLOT_READ_LEN: usize = HEADER_LEN + settings::ENCODED_LEN + 32;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Loaded { slot: Slot, sequence: u32 },
    Created { slot: Slot },
    Replaced { slot: Slot, reason: SlotError },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    Erase,
    Write,
    Verify,
    NoEntropy,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReservationError {
    Read,
    Erase,
    Write,
    Verify,
    CorruptSlot { slot: Slot, error: SlotError },
    CorruptBody(ReservationDecodeError),
    Plan(ReservationPlanError),
    Readback(VerifyBodyError),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ReservationSnapshot {
    state: ReservationState,
    next: Slot,
    next_sequence: u32,
}

pub struct SettingsStore {
    pub(crate) flash: FlashStorage<'static>,
    _trng_source: TrngSource<'static>,
}

impl SettingsStore {
    pub fn new(flash: FLASH<'static>, rng: RNG<'static>, adc: ADC1<'static>) -> Self {
        Self {
            flash: FlashStorage::new(flash),
            _trng_source: TrngSource::new(rng, adc),
        }
    }

    pub(crate) fn fill_true_random(&mut self, out: &mut [u8]) -> Result<(), StoreFault> {
        let trng = Trng::try_new().map_err(|_| StoreFault::Unavailable)?;
        trng.read(out);
        Ok(())
    }

    pub fn load_or_create(&mut self) -> Result<(Settings, Outcome), Error> {
        let mut page_a = [0_u8; SLOT_READ_LEN];
        let mut page_b = [0_u8; SLOT_READ_LEN];
        if self.flash.read(STORE_ORIGIN, &mut page_a).is_err()
            || self.flash.read(STORE_ORIGIN + SECTOR, &mut page_b).is_err()
        {
            return Err(Error::Verify);
        }

        let selection = store::select(&page_a, &page_b);
        if let Some((slot, record)) = selection.active
            && let Ok(settings) = Settings::decode(record.body)
        {
            return Ok((
                settings,
                Outcome::Loaded {
                    slot,
                    sequence: record.sequence,
                },
            ));
        }

        let reason = match (store::decode(&page_a), store::decode(&page_b)) {
            (Err(SlotError::Blank), Err(SlotError::Blank)) => None,
            (Err(other), _) => Some(other),
            (_, Err(other)) => Some(other),
            _ => Some(SlotError::BadLength),
        };

        let mut identity = [0_u8; settings::IDENTITY_LEN];
        self.random(&mut identity).map_err(|_| Error::NoEntropy)?;
        let settings = Settings::new(identity);
        let slot = selection.next;
        self.persist(slot, selection.next_sequence, &settings)?;

        Ok((
            settings,
            match reason {
                None => Outcome::Created { slot },
                Some(reason) => Outcome::Replaced { slot, reason },
            },
        ))
    }

    pub fn save(&mut self, settings: &Settings) -> Result<Outcome, Error> {
        let mut page_a = [0_u8; SLOT_READ_LEN];
        let mut page_b = [0_u8; SLOT_READ_LEN];
        if self.flash.read(STORE_ORIGIN, &mut page_a).is_err()
            || self.flash.read(STORE_ORIGIN + SECTOR, &mut page_b).is_err()
        {
            return Err(Error::Verify);
        }
        let selection = store::select(&page_a, &page_b);
        let slot = selection.next;
        self.persist(slot, selection.next_sequence, settings)?;
        Ok(Outcome::Loaded {
            slot,
            sequence: selection.next_sequence,
        })
    }

    fn persist(&mut self, slot: Slot, sequence: u32, settings: &Settings) -> Result<(), Error> {
        let offset = self.offset(slot);

        let mut body = [0_u8; settings::ENCODED_LEN];
        let body_len = settings.encode(&mut body);

        let mut encoded = [0_u8; store::encoded_len(settings::ENCODED_LEN)];
        let written =
            store::encode(sequence, &body[..body_len], &mut encoded).map_err(|_| Error::Write)?;

        self.flash
            .erase(offset, offset + SECTOR)
            .map_err(|_| Error::Erase)?;
        self.flash
            .write(offset, &encoded[..written])
            .map_err(|_| Error::Write)?;

        let mut check = [0_u8; SLOT_READ_LEN];
        self.flash
            .read(offset, &mut check)
            .map_err(|_| Error::Verify)?;
        match store::decode(&check) {
            Ok(record) if record.sequence == sequence && record.body == &body[..body_len] => Ok(()),
            _ => Err(Error::Verify),
        }
    }

    fn offset(&self, slot: Slot) -> u32 {
        match slot {
            Slot::A => STORE_ORIGIN,
            Slot::B => STORE_ORIGIN + SECTOR,
        }
    }

    pub fn announce_reservation_state(&mut self) -> Result<ReservationState, ReservationError> {
        Ok(self.read_reservation_snapshot()?.state)
    }

    pub fn reserve_announce_lease(&mut self, lease: u64) -> Result<ActiveLease, ReservationError> {
        let snapshot = self.read_reservation_snapshot()?;
        let plan =
            ReservationPlan::for_boot(snapshot.state, lease).map_err(ReservationError::Plan)?;
        let body = plan.encoded_body();
        let slot = snapshot.next;
        let sequence = snapshot.next_sequence;
        let offset = self.reservation_offset(slot);

        let mut encoded =
            [0_u8; radio_hand::store::encoded_len(radio_hand::announce_reservation::BODY_LEN)];
        let written = radio_hand::store::encode(sequence, &body, &mut encoded)
            .map_err(|_| ReservationError::Write)?;
        self.flash
            .erase(offset, offset + SECTOR)
            .map_err(|_| ReservationError::Erase)?;
        self.flash
            .write(offset, &encoded[..written])
            .map_err(|_| ReservationError::Write)?;

        let mut check = [0_u8; ANNOUNCE_RESERVATION_SLOT_READ_LEN];
        self.flash
            .read(offset, &mut check)
            .map_err(|_| ReservationError::Verify)?;
        let record = radio_hand::store::decode(&check)
            .map_err(|error| ReservationError::CorruptSlot { slot, error })?;
        if record.sequence != sequence || record.body != &body {
            return Err(ReservationError::Verify);
        }
        plan.verify_body(Some(record.body))
            .map_err(ReservationError::Readback)
    }

    fn read_reservation_snapshot(&mut self) -> Result<ReservationSnapshot, ReservationError> {
        let mut a = [0_u8; ANNOUNCE_RESERVATION_SLOT_READ_LEN];
        let mut b = [0_u8; ANNOUNCE_RESERVATION_SLOT_READ_LEN];
        self.flash
            .read(ANNOUNCE_RESERVATION_ORIGIN, &mut a)
            .map_err(|_| ReservationError::Read)?;
        self.flash
            .read(ANNOUNCE_RESERVATION_ORIGIN + SECTOR, &mut b)
            .map_err(|_| ReservationError::Read)?;

        reservation_snapshot(&a, &b)
    }

    fn reservation_offset(&self, slot: Slot) -> u32 {
        match slot {
            Slot::A => ANNOUNCE_RESERVATION_ORIGIN,
            Slot::B => ANNOUNCE_RESERVATION_ORIGIN + SECTOR,
        }
    }
}

fn reservation_snapshot(a: &[u8], b: &[u8]) -> Result<ReservationSnapshot, ReservationError> {
    let decoded_a = radio_hand::store::decode(a);
    let decoded_b = radio_hand::store::decode(b);
    let selection = radio_hand::store::select(a, b);
    let state = match selection.active {
        Some((_, record)) => {
            ReservationState::decode(Some(record.body)).map_err(ReservationError::CorruptBody)?
        }
        None if slot_is_erased(a) && slot_is_erased(b) => ReservationState::uncommissioned(),
        None => {
            if let Some(error) = nonblank_slot_error(decoded_a, a) {
                return Err(ReservationError::CorruptSlot {
                    slot: Slot::A,
                    error,
                });
            }
            if let Some(error) = nonblank_slot_error(decoded_b, b) {
                return Err(ReservationError::CorruptSlot {
                    slot: Slot::B,
                    error,
                });
            }
            unreachable!("store::select has no active record only when both decode fail")
        }
    };
    Ok(ReservationSnapshot {
        state,
        next: selection.next,
        next_sequence: selection.next_sequence,
    })
}

fn slot_is_erased(slot: &[u8]) -> bool {
    slot.iter().all(|byte| *byte == 0xFF)
}

fn nonblank_slot_error(
    decoded: Result<radio_hand::store::Record<'_>, SlotError>,
    bytes: &[u8],
) -> Option<SlotError> {
    match decoded {
        Ok(_) => None,
        Err(SlotError::Blank) if slot_is_erased(bytes) => None,
        Err(SlotError::Blank) => Some(SlotError::BadMagic),
        Err(error) => Some(error),
    }
}

#[cfg(test)]
mod reservation_tests {
    use super::*;

    const SLOT_LEN: usize = ANNOUNCE_RESERVATION_SLOT_READ_LEN;

    fn blank() -> [u8; SLOT_LEN] {
        [0xFF; SLOT_LEN]
    }

    fn written(sequence: u32, body: &[u8]) -> [u8; SLOT_LEN] {
        let mut slot = blank();
        radio_hand::store::encode(sequence, body, &mut slot).expect("reservation fits");
        slot
    }

    #[test]
    fn only_two_erased_slots_are_uncommissioned() {
        let snapshot = reservation_snapshot(&blank(), &blank()).expect("fresh pair");
        assert_eq!(snapshot.state, ReservationState::Uncommissioned);
        assert_eq!(snapshot.next, Slot::A);
        assert_eq!(snapshot.next_sequence, 0);
    }

    #[test]
    fn a_nonblank_corrupt_slot_is_not_a_fresh_pair() {
        let mut corrupt = blank();
        corrupt[0] = 0;
        assert_eq!(
            reservation_snapshot(&corrupt, &blank()),
            Err(ReservationError::CorruptSlot {
                slot: Slot::A,
                error: SlotError::BadMagic,
            })
        );
    }

    #[test]
    fn a_partially_erased_header_is_not_a_blank_slot() {
        let mut partial = blank();
        partial[HEADER_LEN] = 0;
        assert_eq!(
            reservation_snapshot(&partial, &blank()),
            Err(ReservationError::CorruptSlot {
                slot: Slot::A,
                error: SlotError::BadMagic,
            })
        );
    }

    #[test]
    fn valid_outer_record_decodes_the_authoritative_ceiling() {
        let plan = ReservationPlan::with_default_lease(ReservationState::Uncommissioned).unwrap();
        let a = written(7, &plan.encoded_body());
        let snapshot = reservation_snapshot(&a, &blank()).expect("valid pair");
        assert_eq!(
            snapshot.state.through(),
            Some(radio_hand::announce_reservation::DEFAULT_LEASE)
        );
        assert_eq!(snapshot.next, Slot::B);
        assert_eq!(snapshot.next_sequence, 8);
    }

    #[test]
    fn valid_outer_record_with_bad_body_is_corrupt() {
        let a = written(0, &[0; radio_hand::announce_reservation::BODY_LEN]);
        assert!(matches!(
            reservation_snapshot(&a, &blank()),
            Err(ReservationError::CorruptBody(
                ReservationDecodeError::BadMagic
            ))
        ));
    }

    #[test]
    fn a_torn_newer_slot_leaves_the_older_ceiling_authoritative() {
        let plan = ReservationPlan::with_default_lease(ReservationState::Uncommissioned).unwrap();
        let a = written(3, &plan.encoded_body());
        let mut torn_b = written(4, &plan.encoded_body());
        torn_b[HEADER_LEN + 1] ^= 1;
        let snapshot = reservation_snapshot(&a, &torn_b).expect("older record survives");
        assert_eq!(
            snapshot.state.through(),
            Some(radio_hand::announce_reservation::DEFAULT_LEASE)
        );
        assert_eq!(snapshot.next, Slot::B);
        assert_eq!(snapshot.next_sequence, 4);
    }
}

impl BoardStore for SettingsStore {
    fn random(&mut self, out: &mut [u8]) -> Result<(), StoreFault> {
        self.fill_true_random(out)
    }

    fn save(&mut self, settings: &Settings) -> Result<(), StoreFault> {
        SettingsStore::save(self, settings)
            .map(|_| ())
            .map_err(|_| StoreFault::Write)
    }
}

pub fn describe(outcome: Outcome, out: &mut [u8; 48]) -> usize {
    let (label, slot, sequence) = match outcome {
        Outcome::Loaded { slot, sequence } => (&b"loaded"[..], slot, Some(sequence)),
        Outcome::Created { slot } => (&b"created"[..], slot, None),
        Outcome::Replaced { slot, .. } => (&b"replaced"[..], slot, None),
    };

    let mut at = 0;
    let mut push = |bytes: &[u8], at: &mut usize| {
        let end = (*at + bytes.len()).min(out.len());
        out[*at..end].copy_from_slice(&bytes[..end - *at]);
        *at = end;
    };

    push(b"identity=", &mut at);
    push(label, &mut at);
    push(b" slot=", &mut at);
    push(
        match slot {
            Slot::A => b"A",
            Slot::B => b"B",
        },
        &mut at,
    );
    if let Some(sequence) = sequence {
        push(b" seq=", &mut at);
        let mut digits = [0_u8; 10];
        let mut count = 0;
        let mut value = sequence;
        loop {
            digits[count] = b'0' + (value % 10) as u8;
            count += 1;
            value /= 10;
            if value == 0 {
                break;
            }
        }
        for index in (0..count).rev() {
            push(&[digits[index]], &mut at);
        }
    }
    push(b"\r\n", &mut at);
    at
}
