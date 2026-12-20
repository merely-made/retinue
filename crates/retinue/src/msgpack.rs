extern crate alloc;

use alloc::string::String;
use alloc::vec::Vec;

pub const MAX_DEPTH: u32 = 16;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Value {
    Nil,
    Bool(bool),
    Uint(u64),
    Int(i64),
    Str(String),
    Bin(Vec<u8>),
    Array(Vec<Value>),
    Map(Vec<(Value, Value)>),
}

impl Value {
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Self::Str(value) => Some(value),
            _ => None,
        }
    }

    pub fn as_bin(&self) -> Option<&[u8]> {
        match self {
            Self::Bin(value) => Some(value),
            _ => None,
        }
    }

    pub fn as_map(&self) -> Option<&[(Value, Value)]> {
        match self {
            Self::Map(entries) => Some(entries),
            _ => None,
        }
    }

    pub fn get(&self, key: &str) -> Option<&Value> {
        self.as_map()?
            .iter()
            .find(|(name, _)| name.as_str() == Some(key))
            .map(|(_, value)| value)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    Truncated,
    Unsupported,
    BadUtf8,
    TooDeep,
    Trailing,
}

pub fn encode(value: &Value) -> Vec<u8> {
    let mut out = Vec::new();
    write(value, &mut out);
    out
}

fn write(value: &Value, out: &mut Vec<u8>) {
    match value {
        Value::Nil => out.push(0xc0),
        Value::Bool(false) => out.push(0xc2),
        Value::Bool(true) => out.push(0xc3),
        Value::Uint(n) => write_uint(*n, out),
        Value::Int(n) => write_int(*n, out),
        Value::Str(text) => {
            write_len(text.len(), 0xa0, 0xd9, 0xda, 0xdb, true, out);
            out.extend_from_slice(text.as_bytes());
        }
        Value::Bin(bytes) => {
            write_len(bytes.len(), 0, 0xc4, 0xc5, 0xc6, false, out);
            out.extend_from_slice(bytes);
        }
        Value::Array(items) => {
            write_count(items.len(), 0x90, 0xdc, 0xdd, out);
            for item in items {
                write(item, out);
            }
        }
        Value::Map(entries) => {
            write_count(entries.len(), 0x80, 0xde, 0xdf, out);
            for (key, value) in entries {
                write(key, out);
                write(value, out);
            }
        }
    }
}

fn write_uint(n: u64, out: &mut Vec<u8>) {
    match n {
        0..=0x7f => out.push(n as u8),
        0x80..=0xff => {
            out.push(0xcc);
            out.push(n as u8);
        }
        0x100..=0xffff => {
            out.push(0xcd);
            out.extend_from_slice(&(n as u16).to_be_bytes());
        }
        0x1_0000..=0xffff_ffff => {
            out.push(0xce);
            out.extend_from_slice(&(n as u32).to_be_bytes());
        }
        _ => {
            out.push(0xcf);
            out.extend_from_slice(&n.to_be_bytes());
        }
    }
}

fn write_int(n: i64, out: &mut Vec<u8>) {
    if n >= 0 {
        write_uint(n as u64, out);
        return;
    }
    match n {
        -32..=-1 => out.push(n as i8 as u8),
        -128..=-33 => {
            out.push(0xd0);
            out.push(n as i8 as u8);
        }
        -32768..=-129 => {
            out.push(0xd1);
            out.extend_from_slice(&(n as i16).to_be_bytes());
        }
        -2_147_483_648..=-32769 => {
            out.push(0xd2);
            out.extend_from_slice(&(n as i32).to_be_bytes());
        }
        _ => {
            out.push(0xd3);
            out.extend_from_slice(&n.to_be_bytes());
        }
    }
}

fn write_len(
    len: usize,
    fixed: u8,
    u8_tag: u8,
    u16_tag: u8,
    u32_tag: u8,
    has_fixed: bool,
    out: &mut Vec<u8>,
) {
    if has_fixed && len < 32 {
        out.push(fixed | len as u8);
    } else if len < 0x100 {
        out.push(u8_tag);
        out.push(len as u8);
    } else if len < 0x1_0000 {
        out.push(u16_tag);
        out.extend_from_slice(&(len as u16).to_be_bytes());
    } else {
        out.push(u32_tag);
        out.extend_from_slice(&(len as u32).to_be_bytes());
    }
}

fn write_count(count: usize, fixed: u8, u16_tag: u8, u32_tag: u8, out: &mut Vec<u8>) {
    if count < 16 {
        out.push(fixed | count as u8);
    } else if count < 0x1_0000 {
        out.push(u16_tag);
        out.extend_from_slice(&(count as u16).to_be_bytes());
    } else {
        out.push(u32_tag);
        out.extend_from_slice(&(count as u32).to_be_bytes());
    }
}

pub fn decode(bytes: &[u8]) -> Result<Value, Error> {
    let mut at = 0;
    let value = read(bytes, &mut at, 0)?;
    if at != bytes.len() {
        return Err(Error::Trailing);
    }
    Ok(value)
}

fn read(bytes: &[u8], at: &mut usize, depth: u32) -> Result<Value, Error> {
    if depth > MAX_DEPTH {
        return Err(Error::TooDeep);
    }
    let tag = *bytes.get(*at).ok_or(Error::Truncated)?;
    *at += 1;
    match tag {
        0x00..=0x7f => Ok(Value::Uint(u64::from(tag))),
        0xe0..=0xff => Ok(Value::Int(i64::from(tag as i8))),
        0x80..=0x8f => read_map(bytes, at, usize::from(tag & 0x0f), depth),
        0x90..=0x9f => read_array(bytes, at, usize::from(tag & 0x0f), depth),
        0xa0..=0xbf => read_str(bytes, at, usize::from(tag & 0x1f)),
        0xc0 => Ok(Value::Nil),
        0xc2 => Ok(Value::Bool(false)),
        0xc3 => Ok(Value::Bool(true)),
        0xc4 => {
            let len = read_len(bytes, at, 1)?;
            read_bin(bytes, at, len)
        }
        0xc5 => {
            let len = read_len(bytes, at, 2)?;
            read_bin(bytes, at, len)
        }
        0xc6 => {
            let len = read_len(bytes, at, 4)?;
            read_bin(bytes, at, len)
        }
        0xcc => Ok(Value::Uint(read_len(bytes, at, 1)? as u64)),
        0xcd => Ok(Value::Uint(read_len(bytes, at, 2)? as u64)),
        0xce => Ok(Value::Uint(read_len(bytes, at, 4)? as u64)),
        0xcf => {
            let raw = take(bytes, at, 8)?;
            let mut wide = [0u8; 8];
            wide.copy_from_slice(raw);
            Ok(Value::Uint(u64::from_be_bytes(wide)))
        }
        0xd0 => Ok(Value::Int(i64::from(take(bytes, at, 1)?[0] as i8))),
        0xd1 => {
            let raw = take(bytes, at, 2)?;
            Ok(Value::Int(i64::from(i16::from_be_bytes([raw[0], raw[1]]))))
        }
        0xd2 => {
            let raw = take(bytes, at, 4)?;
            let mut wide = [0u8; 4];
            wide.copy_from_slice(raw);
            Ok(Value::Int(i64::from(i32::from_be_bytes(wide))))
        }
        0xd3 => {
            let raw = take(bytes, at, 8)?;
            let mut wide = [0u8; 8];
            wide.copy_from_slice(raw);
            Ok(Value::Int(i64::from_be_bytes(wide)))
        }
        0xd9 => {
            let len = read_len(bytes, at, 1)?;
            read_str(bytes, at, len)
        }
        0xda => {
            let len = read_len(bytes, at, 2)?;
            read_str(bytes, at, len)
        }
        0xdb => {
            let len = read_len(bytes, at, 4)?;
            read_str(bytes, at, len)
        }
        0xdc => {
            let count = read_len(bytes, at, 2)?;
            read_array(bytes, at, count, depth)
        }
        0xdd => {
            let count = read_len(bytes, at, 4)?;
            read_array(bytes, at, count, depth)
        }
        0xde => {
            let count = read_len(bytes, at, 2)?;
            read_map(bytes, at, count, depth)
        }
        0xdf => {
            let count = read_len(bytes, at, 4)?;
            read_map(bytes, at, count, depth)
        }
        _ => Err(Error::Unsupported),
    }
}

fn read_len(bytes: &[u8], at: &mut usize, width: usize) -> Result<usize, Error> {
    let raw = take(bytes, at, width)?;
    let mut len = 0usize;
    for byte in raw {
        len = len.checked_mul(256).ok_or(Error::Truncated)?;
        len = len
            .checked_add(usize::from(*byte))
            .ok_or(Error::Truncated)?;
    }
    Ok(len)
}

fn take<'a>(bytes: &'a [u8], at: &mut usize, len: usize) -> Result<&'a [u8], Error> {
    let end = at.checked_add(len).ok_or(Error::Truncated)?;
    let slice = bytes.get(*at..end).ok_or(Error::Truncated)?;
    *at = end;
    Ok(slice)
}

fn read_str(bytes: &[u8], at: &mut usize, len: usize) -> Result<Value, Error> {
    let raw = take(bytes, at, len)?;
    let text = core::str::from_utf8(raw).map_err(|_| Error::BadUtf8)?;
    Ok(Value::Str(String::from(text)))
}

fn read_bin(bytes: &[u8], at: &mut usize, len: usize) -> Result<Value, Error> {
    Ok(Value::Bin(take(bytes, at, len)?.to_vec()))
}

fn read_array(bytes: &[u8], at: &mut usize, count: usize, depth: u32) -> Result<Value, Error> {
    if count > bytes.len().saturating_sub(*at) {
        return Err(Error::Truncated);
    }
    let mut items = Vec::with_capacity(count);
    for _ in 0..count {
        items.push(read(bytes, at, depth + 1)?);
    }
    Ok(Value::Array(items))
}

fn read_map(bytes: &[u8], at: &mut usize, count: usize, depth: u32) -> Result<Value, Error> {
    let pairs = count.checked_mul(2).ok_or(Error::Truncated)?;
    if pairs > bytes.len().saturating_sub(*at) {
        return Err(Error::Truncated);
    }
    let mut entries = Vec::with_capacity(count);
    for _ in 0..count {
        let key = read(bytes, at, depth + 1)?;
        let value = read(bytes, at, depth + 1)?;
        entries.push((key, value));
    }
    Ok(Value::Map(entries))
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    fn round_trip(value: Value) {
        let bytes = encode(&value);
        assert_eq!(decode(&bytes).unwrap(), value);
    }

    #[test]
    fn encodes_the_shortest_header_for_each_width() {
        assert_eq!(encode(&Value::Uint(0x7f)), vec![0x7f]);
        assert_eq!(encode(&Value::Uint(0x80)), vec![0xcc, 0x80]);
        assert_eq!(encode(&Value::Uint(0x100)), vec![0xcd, 0x01, 0x00]);
        assert_eq!(
            encode(&Value::Uint(0x1_0000)),
            vec![0xce, 0x00, 0x01, 0x00, 0x00]
        );
        assert_eq!(encode(&Value::Int(-1)), vec![0xff]);
        assert_eq!(encode(&Value::Int(-32)), vec![0xe0]);
        assert_eq!(encode(&Value::Int(-33)), vec![0xd0, 0xdf]);
        assert_eq!(encode(&Value::Int(-129)), vec![0xd1, 0xff, 0x7f]);
    }

    #[test]
    fn a_non_negative_int_takes_the_shorter_unsigned_encoding() {
        for n in [0_i64, 5, 127, 128, 300] {
            assert_eq!(encode(&Value::Int(n)), encode(&Value::Uint(n as u64)));
            assert_eq!(
                decode(&encode(&Value::Int(n))).unwrap(),
                Value::Uint(n as u64)
            );
        }
        assert_eq!(
            encode(&Value::Str("one".into())),
            vec![0xa3, b'o', b'n', b'e']
        );
        assert_eq!(encode(&Value::Bin(vec![1, 2])), vec![0xc4, 0x02, 1, 2]);
        assert_eq!(encode(&Value::Array(vec![Value::Nil])), vec![0x91, 0xc0]);
    }

    #[test]
    fn round_trips_the_shapes_the_envelope_uses() {
        round_trip(Value::Map(vec![
            (Value::Str("hashtype".into()), Value::Str("sha256".into())),
            (Value::Str("hash".into()), Value::Bin(vec![0xaa; 32])),
            (
                Value::Str("meta".into()),
                Value::Map(vec![
                    (Value::Str("version".into()), Value::Uint(3)),
                    (
                        Value::Str("tags".into()),
                        Value::Array(vec![Value::Str("one".into()), Value::Str("two".into())]),
                    ),
                    (Value::Str("stable".into()), Value::Bool(true)),
                ]),
            ),
        ]));
    }

    #[test]
    fn round_trips_lengths_that_cross_every_header_boundary() {
        for len in [0, 31, 32, 255, 256, 300] {
            round_trip(Value::Str("x".repeat(len)));
            round_trip(Value::Bin(vec![0x5a; len]));
        }
        for count in [0, 15, 16, 20] {
            round_trip(Value::Array(vec![Value::Uint(1); count]));
            round_trip(Value::Map(vec![(Value::Uint(1), Value::Nil); count]));
        }
    }

    #[test]
    fn a_container_cannot_claim_more_elements_than_bytes_remain() {
        assert_eq!(
            decode(&[0xdf, 0xff, 0xff, 0xff, 0xff]),
            Err(Error::Truncated)
        );
        assert_eq!(
            decode(&[0xdd, 0xff, 0xff, 0xff, 0xff]),
            Err(Error::Truncated)
        );
        assert_eq!(
            decode(&[0xc6, 0xff, 0xff, 0xff, 0xff]),
            Err(Error::Truncated)
        );
    }

    #[test]
    fn nesting_is_bounded() {
        let deep: Vec<u8> = core::iter::repeat_n(0x91, MAX_DEPTH as usize + 2)
            .chain(core::iter::once(0xc0))
            .collect();
        assert_eq!(decode(&deep), Err(Error::TooDeep));
    }

    #[test]
    fn trailing_bytes_are_refused() {
        assert_eq!(decode(&[0xc0, 0xc0]), Err(Error::Trailing));
    }

    #[test]
    fn unsupported_types_are_refused_rather_than_guessed() {
        assert_eq!(
            decode(&[0xcb, 0, 0, 0, 0, 0, 0, 0, 0]),
            Err(Error::Unsupported)
        );
        assert_eq!(decode(&[0xd4, 0x00, 0x00]), Err(Error::Unsupported));
    }

    #[test]
    fn a_string_that_is_not_utf8_is_refused() {
        assert_eq!(decode(&[0xa1, 0xff]), Err(Error::BadUtf8));
    }

    #[test]
    fn get_finds_string_keys_and_ignores_others() {
        let map = Value::Map(vec![
            (Value::Uint(1), Value::Str("not a key".into())),
            (Value::Str("name".into()), Value::Str("retinue".into())),
        ]);
        assert_eq!(map.get("name").and_then(Value::as_str), Some("retinue"));
        assert!(map.get("missing").is_none());
    }
}
