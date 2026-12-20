#![cfg(feature = "compression")]

use retinue::Error;
use retinue::resource::{Incoming, advertise, compress, content};

#[test]
fn a_bz2_bomb_is_refused_at_the_limit() {
    const BOMB: usize = 32 * 1024 * 1024;
    const LIMIT: usize = 64 * 1024;

    let bomb = {
        use std::io::Write;
        let mut encoder = bzip2::write::BzEncoder::new(Vec::new(), bzip2::Compression::fast());
        let chunk = vec![0_u8; 1024 * 1024];
        for _ in 0..BOMB / chunk.len() {
            encoder.write_all(&chunk).unwrap();
        }
        encoder.finish().unwrap()
    };
    assert!(bomb.len() < 64 * 1024, "a small packet's worth of bomb");

    let random_hash = [7, 7, 7, 7];
    let claimed = compress(b"small");
    let (advertisement, _) = advertise(b"small", &claimed, random_hash, true);
    let incoming = Incoming::new(&advertisement).unwrap();
    let decrypted = content(&bomb, &random_hash);

    assert_eq!(
        incoming.recover_with_limit(&decrypted, LIMIT),
        Err(Error::DecompressionLimit)
    );
}
