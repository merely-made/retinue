use alloc::vec::Vec;

use crate::{Error, Result};

pub fn compress(content: &[u8]) -> Vec<u8> {
    compress_after(Vec::new(), content)
}

pub(crate) fn compress_after(out: Vec<u8>, content: &[u8]) -> Vec<u8> {
    use std::io::Write;
    let mut enc = bzip2::write::BzEncoder::new(out, bzip2::Compression::best());
    enc.write_all(content)
        .expect("writing to a Vec cannot fail");
    enc.finish().expect("finishing a Vec encoder cannot fail")
}

pub fn decompress(compressed: &[u8]) -> Result<Vec<u8>> {
    use std::io::Read;
    let mut dec = bzip2::read::BzDecoder::new(compressed);
    let mut out = Vec::new();
    dec.read_to_end(&mut out).map_err(|_| Error::BadPadding)?;
    Ok(out)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BoundedDecompressError {
    InvalidData,
    LimitExceeded,
}

pub(crate) fn decompress_bounded(
    compressed: &[u8],
    limit: usize,
) -> core::result::Result<Vec<u8>, BoundedDecompressError> {
    use std::io::Read;

    const INITIAL: usize = 4096;

    let capacity = limit
        .checked_add(1)
        .filter(|&n| n <= isize::MAX as usize)
        .ok_or(BoundedDecompressError::LimitExceeded)?;
    let mut output = Vec::new();
    let mut decoder = bzip2::read::BzDecoder::new(compressed);
    let mut used = 0;
    loop {
        if used == output.len() {
            if used == capacity {
                return Err(BoundedDecompressError::LimitExceeded);
            }
            let grown = used
                .saturating_mul(2)
                .clamp(INITIAL.min(capacity), capacity);
            output.reserve_exact(grown - used);
            output.resize(grown, 0);
        }
        let n = decoder
            .read(&mut output[used..])
            .map_err(|_| BoundedDecompressError::InvalidData)?;
        if n == 0 {
            output.truncate(used);
            return Ok(output);
        }
        used += n;
    }
}
