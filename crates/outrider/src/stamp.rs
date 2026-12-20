use alloc::vec::Vec;

use hkdf::Hkdf;
use sha2::{Digest, Sha256};

#[cfg(feature = "std")]
mod parallel;
#[cfg(feature = "std")]
pub use parallel::{find_parallel, find_parallel_cost};
pub use retinue::stamp::StampCost;

pub const STAMP_LEN: usize = 32;
pub const WORKBLOCK_BYTES_PER_ROUND: usize = 256;
pub const MESSAGE_WORKBLOCK_ROUNDS: u32 = 3_000;
pub const PROPAGATION_WORKBLOCK_ROUNDS: u32 = 1_000;
const MAX_UINT_LEN: usize = 9;

pub fn workblock(material: &[u8], rounds: u32) -> Vec<u8> {
    let mut block = Vec::with_capacity(rounds as usize * WORKBLOCK_BYTES_PER_ROUND);
    for round in 0..rounds {
        let start = block.len();
        block.resize(start + WORKBLOCK_BYTES_PER_ROUND, 0);
        expand_round(material, round, &mut block[start..]);
    }
    block
}

fn expand_round(material: &[u8], round: u32, out: &mut [u8]) {
    let mut encoded = [0_u8; MAX_UINT_LEN];
    let width = write_uint(&mut encoded, u64::from(round));
    let mut salt = Sha256::new();
    salt.update(material);
    salt.update(&encoded[..width]);

    Hkdf::<Sha256>::new(Some(&salt.finalize()), material)
        .expand(&[], out)
        .expect("256 bytes is a valid HKDF-SHA256 output length");
}

pub fn value_streamed(material: &[u8], rounds: u32, stamp: &[u8; STAMP_LEN]) -> u16 {
    let mut derivation = Derivation::new(material, rounds);
    derivation.advance(rounds);
    derivation
        .value(stamp)
        .expect("the whole round budget was advanced")
}

pub struct Derivation<'a> {
    material: &'a [u8],
    hash: Sha256,
    round: u32,
    rounds: u32,
}

impl<'a> Derivation<'a> {
    pub fn new(material: &'a [u8], rounds: u32) -> Self {
        Self {
            material,
            hash: Sha256::new(),
            round: 0,
            rounds,
        }
    }

    pub fn advance(&mut self, budget: u32) -> u32 {
        let mut round_block = [0_u8; WORKBLOCK_BYTES_PER_ROUND];
        let until = self.rounds.min(self.round.saturating_add(budget));
        while self.round < until {
            expand_round(self.material, self.round, &mut round_block);
            self.hash.update(round_block);
            self.round += 1;
        }
        self.rounds - self.round
    }

    pub fn done(&self) -> bool {
        self.round == self.rounds
    }

    pub fn value(&self, stamp: &[u8; STAMP_LEN]) -> Option<u16> {
        if !self.done() {
            return None;
        }
        let mut hash = self.hash.clone();
        hash.update(stamp);
        Some(leading_zero_bits(&hash.finalize()))
    }

    pub fn mint(
        &self,
        target: u16,
        seed: &mut [u8; STAMP_LEN],
        attempts: u64,
    ) -> Option<([u8; STAMP_LEN], u16)> {
        if !self.done() {
            return None;
        }
        mint_from(&self.hash, target, seed, attempts)
    }
}

fn mint_from(
    midstate: &Sha256,
    target: u16,
    seed: &mut [u8; STAMP_LEN],
    attempts: u64,
) -> Option<([u8; STAMP_LEN], u16)> {
    if target > 256 {
        return None;
    }
    for _ in 0..attempts {
        let mut hash = midstate.clone();
        hash.update(*seed);
        let score = leading_zero_bits(&hash.finalize());
        if score >= target {
            return Some((*seed, score));
        }
        increment(seed);
    }
    None
}

pub fn value(workblock: &[u8], stamp: &[u8; STAMP_LEN]) -> u16 {
    let mut hash = Sha256::new();
    hash.update(workblock);
    hash.update(stamp);
    leading_zero_bits(&hash.finalize())
}

pub fn valid(workblock: &[u8], stamp: &[u8; STAMP_LEN], target: u16) -> bool {
    target <= 256 && value(workblock, stamp) >= target
}

pub fn valid_streamed(material: &[u8], rounds: u32, stamp: &[u8; STAMP_LEN], target: u16) -> bool {
    target <= 256 && value_streamed(material, rounds, stamp) >= target
}

pub fn propagation_value(transient_id: &[u8; 32], stamp: &[u8; STAMP_LEN]) -> u16 {
    value_streamed(transient_id, PROPAGATION_WORKBLOCK_ROUNDS, stamp)
}

pub fn propagation_valid(transient_id: &[u8; 32], stamp: &[u8; STAMP_LEN], target: u16) -> bool {
    target <= 256 && propagation_value(transient_id, stamp) >= target
}

pub fn find(
    workblock: &[u8],
    target: u16,
    mut seed: [u8; STAMP_LEN],
    max_attempts: u64,
) -> Option<([u8; STAMP_LEN], u16)> {
    let mut midstate = Sha256::new();
    midstate.update(workblock);
    mint_from(&midstate, target, &mut seed, max_attempts)
}

pub fn bare_cost(material: &[u8], stamp: &[u8; STAMP_LEN], cost: StampCost) -> Option<u16> {
    valid_cost(material, stamp, cost).then(|| value(material, stamp))
}

pub fn bare_target(material: &[u8], stamp: &[u8; STAMP_LEN], target: u16) -> Option<u16> {
    valid(material, stamp, target).then(|| value(material, stamp))
}

pub fn valid_cost(workblock: &[u8], stamp: &[u8; STAMP_LEN], cost: StampCost) -> bool {
    let digest: [u8; 32] = Sha256::new()
        .chain_update(workblock)
        .chain_update(stamp)
        .finalize()
        .into();
    cost.accepts_digest(&digest)
}

pub fn valid_streamed_cost(
    material: &[u8],
    rounds: u32,
    stamp: &[u8; STAMP_LEN],
    cost: StampCost,
) -> bool {
    let mut derivation = Derivation::new(material, rounds);
    derivation.advance(rounds);
    derivation.valid_cost(stamp, cost).unwrap_or(false)
}

pub fn value_streamed_fractional(material: &[u8], rounds: u32, stamp: &[u8; STAMP_LEN]) -> f64 {
    let mut derivation = Derivation::new(material, rounds);
    derivation.advance(rounds);
    derivation
        .value_fractional(stamp)
        .expect("finished derivation")
}

impl Derivation<'_> {
    fn digest(&self, stamp: &[u8; STAMP_LEN]) -> Option<[u8; 32]> {
        if !self.done() {
            return None;
        }
        Some(self.hash.clone().chain_update(stamp).finalize().into())
    }
    pub fn valid_cost(&self, stamp: &[u8; STAMP_LEN], cost: StampCost) -> Option<bool> {
        Some(cost.accepts_digest(&self.digest(stamp)?))
    }
    pub fn value_fractional(&self, stamp: &[u8; STAMP_LEN]) -> Option<f64> {
        Some(retinue::stamp::value_of_digest(&self.digest(stamp)?))
    }
    pub fn mint_cost(
        &self,
        cost: StampCost,
        seed: &mut [u8; STAMP_LEN],
        attempts: u64,
    ) -> Option<([u8; STAMP_LEN], u16)> {
        if !self.done() {
            return None;
        }
        for _ in 0..attempts {
            let digest = self.digest(seed)?;
            if cost.accepts_digest(&digest) {
                return Some((*seed, leading_zero_bits(&digest)));
            }
            increment(seed);
        }
        None
    }
}

pub fn find_streamed_cost(
    material: &[u8],
    rounds: u32,
    cost: StampCost,
    mut seed: [u8; STAMP_LEN],
    max_attempts: u64,
) -> Option<([u8; STAMP_LEN], u16)> {
    let mut derivation = Derivation::new(material, rounds);
    derivation.advance(rounds);
    derivation.mint_cost(cost, &mut seed, max_attempts)
}

fn write_uint(out: &mut [u8; MAX_UINT_LEN], value: u64) -> usize {
    fn tagged(out: &mut [u8; MAX_UINT_LEN], marker: u8, bytes: &[u8]) -> usize {
        out[0] = marker;
        out[1..=bytes.len()].copy_from_slice(bytes);
        1 + bytes.len()
    }
    match value {
        0..=0x7f => {
            out[0] = value as u8;
            1
        }
        0x80..=0xff => tagged(out, 0xcc, &[value as u8]),
        0x100..=0xffff => tagged(out, 0xcd, &(value as u16).to_be_bytes()),
        0x1_0000..=0xffff_ffff => tagged(out, 0xce, &(value as u32).to_be_bytes()),
        _ => tagged(out, 0xcf, &value.to_be_bytes()),
    }
}

pub fn find_streamed(
    material: &[u8],
    rounds: u32,
    target: u16,
    mut seed: [u8; STAMP_LEN],
    max_attempts: u64,
) -> Option<([u8; STAMP_LEN], u16)> {
    if target > 256 {
        return None;
    }
    let mut derivation = Derivation::new(material, rounds);
    derivation.advance(rounds);
    derivation.mint(target, &mut seed, max_attempts)
}

fn increment(stamp: &mut [u8; STAMP_LEN]) {
    for byte in stamp.iter_mut().rev() {
        let (next, carried) = byte.overflowing_add(1);
        *byte = next;
        if !carried {
            break;
        }
    }
}

fn leading_zero_bits(bytes: &[u8]) -> u16 {
    let mut count = 0;
    for byte in bytes {
        if *byte == 0 {
            count += 8;
        } else {
            count += byte.leading_zeros() as u16;
            break;
        }
    }
    count
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_round_matches_the_stock_oracle() {
        let material: Vec<u8> = (0..32).collect();
        let block = workblock(&material, 1);
        assert_eq!(block.len(), 256);
        assert_eq!(
            hex::encode(&block[..32]),
            "c025bbe68a4017092b9878de5c0819fafc668096b2208a3f1caa61563d5d7bd4"
        );
        assert_eq!(
            hex::encode(Sha256::digest(&block)),
            "7fbf49b7a5e79e4a70268b4267e6f9abb6540f8b265b6fb13ed9b58494c7a581"
        );
    }

    #[test]
    fn captured_propagation_stamp_has_stock_value_fourteen() {
        let transient_id =
            hex::decode("511062e686831fddd01061401b86c69d1e7d672595be43a54a7046f1c118698c")
                .unwrap()
                .try_into()
                .unwrap();
        let stamp = hex::decode("016782ee98406598318eb0bc18a5065b2f6d64e8ac419a1a30c816180e4da7e5")
            .unwrap()
            .try_into()
            .unwrap();
        assert_eq!(propagation_value(&transient_id, &stamp), 14);
        assert!(propagation_valid(&transient_id, &stamp, 13));
        assert!(!propagation_valid(&transient_id, &stamp, 15));
    }

    #[cfg(feature = "std")]
    #[test]
    fn the_narrow_encoding_is_the_one_rmpv_writes() {
        let boundaries = [
            0_u64,
            1,
            0x7f,
            0x80,
            0xff,
            0x100,
            0xffff,
            0x1_0000,
            0xffff_ffff,
            0x1_0000_0000,
            u64::MAX,
        ];
        let sweep = boundaries.iter().copied().chain(0..4096).chain([
            MESSAGE_WORKBLOCK_ROUNDS as u64,
            PROPAGATION_WORKBLOCK_ROUNDS as u64,
        ]);
        for value in sweep {
            let mut buffer = [0_u8; MAX_UINT_LEN];
            let width = write_uint(&mut buffer, value);
            let mine = &buffer[..width];

            let mut theirs = Vec::new();
            rmpv::encode::write_value(&mut theirs, &rmpv::Value::from(value)).unwrap();

            assert_eq!(
                mine,
                &theirs[..],
                "{value} encodes differently than rmpv writes it"
            );
        }
    }

    #[test]
    fn the_streamed_score_is_the_materialised_one() {
        let material: Vec<u8> = (0..32).collect();
        let stamp = [0x5a_u8; STAMP_LEN];
        for rounds in [0_u32, 1, 2, 7, 64] {
            assert_eq!(
                value_streamed(&material, rounds, &stamp),
                value(&workblock(&material, rounds), &stamp),
                "{rounds} rounds",
            );
        }
    }

    #[test]
    fn streamed_and_materialised_mints_agree() {
        let material: Vec<u8> = (0..32).collect();
        for rounds in [1_u32, 3, 16] {
            let block = workblock(&material, rounds);
            let materialised = find(&block, 6, [7; STAMP_LEN], 100_000).unwrap();
            let streamed = find_streamed(&material, rounds, 6, [7; STAMP_LEN], 100_000).unwrap();
            assert_eq!(streamed, materialised, "{rounds} rounds");
            assert_eq!(
                value_streamed(&material, rounds, &streamed.0),
                streamed.1,
                "{rounds} rounds",
            );
        }
    }

    #[test]
    fn a_derivation_advanced_in_slices_scores_the_same() {
        let material: Vec<u8> = (0..32).collect();
        let stamp = [0x5a_u8; STAMP_LEN];
        let whole = value_streamed(&material, 64, &stamp);

        let mut derivation = Derivation::new(&material, 64);
        assert!(
            derivation.value(&stamp).is_none(),
            "unfinished must refuse to score"
        );
        for budget in [1_u32, 0, 7, 17, 3].iter().cycle() {
            if derivation.advance(*budget) == 0 {
                break;
            }
        }
        assert!(derivation.done());
        assert_eq!(derivation.value(&stamp), Some(whole));
    }

    #[test]
    fn a_mint_paused_and_resumed_finds_the_same_stamp() {
        let material: Vec<u8> = (0..32).collect();
        let expected = find_streamed(&material, 3, 6, [7; STAMP_LEN], 100_000).unwrap();

        let mut derivation = Derivation::new(&material, 3);
        derivation.advance(3);
        let mut seed = [7_u8; STAMP_LEN];
        let mut found = None;
        for _ in 0..100_000 {
            if let Some(hit) = derivation.mint(6, &mut seed, 16) {
                found = Some(hit);
                break;
            }
        }
        assert_eq!(found, Some(expected));
    }

    #[test]
    fn bounded_search_finds_and_scores_a_nonce() {
        let block = workblock(&[0x41; 32], 1);
        let (stamp, score) = find(&block, 8, [0; STAMP_LEN], 10_000).unwrap();
        assert!(score >= 8);
        assert_eq!(value(&block, &stamp), score);
    }
}
