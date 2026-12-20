use crate::token::IV_LEN;

pub(super) fn fill_random(buf: &mut [u8]) {
    getrandom::fill(buf).expect("OS CSPRNG unavailable");
}

pub(super) fn ephemeral_seed() -> [u8; 64] {
    let mut seed = [0u8; 64];
    fill_random(&mut seed);
    seed
}

pub(super) fn next_iv() -> [u8; IV_LEN] {
    let mut iv = [0u8; IV_LEN];
    fill_random(&mut iv);
    iv
}
