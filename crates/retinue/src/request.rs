#[allow(unused_imports)]
use alloc::vec;
#[allow(unused_imports)]
use alloc::string::ToString;

use alloc::vec::Vec;

use crate::hash::AddressHash;
use crate::{Error, Result};

mod string_map;
pub use string_map::{StringMapLimits, StringMapRequest};

#[derive(Clone, Debug, PartialEq)]
pub struct Request {
    pub path_hash: AddressHash,
    pub data: Vec<u8>,
    pub time: f64,
}

impl Request {
    pub fn new(path: &[u8], data: Vec<u8>, time: f64) -> Self {
        Self {
            path_hash: AddressHash::of(path),
            data,
            time,
        }
    }

    pub fn pack(&self) -> Vec<u8> {
        let mut out = Vec::new();
        out.push(0x93);
        write_f64(&mut out, self.time);
        write_bin(&mut out, self.path_hash.as_slice());
        write_bin(&mut out, &self.data);
        out
    }

    pub fn pack_without_data(path: &[u8], time: f64) -> Vec<u8> {
        let mut out = Vec::new();
        out.push(0x93);
        write_f64(&mut out, time);
        write_bin(&mut out, AddressHash::of(path).as_slice());
        out.push(0xc0);
        out
    }

    pub fn unpack(bytes: &[u8]) -> Result<Self> {
        let mut r = Reader::new(bytes);
        if r.array_header()? != 3 {
            return Err(Error::BadRequest);
        }
        let time = r.f64()?;
        let path = r.bin()?;
        let path_hash = AddressHash::from_slice(path).ok_or(Error::BadRequest)?;
        let data = r.bin()?.to_vec();
        Ok(Self {
            path_hash,
            data,
            time,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Response {
    pub request_id: AddressHash,
    pub data: Vec<u8>,
}

impl Response {
    pub fn new(request_id: AddressHash, data: Vec<u8>) -> Self {
        Self { request_id, data }
    }

    pub fn pack(&self) -> Vec<u8> {
        let mut out = Vec::new();
        out.push(0x92);
        write_bin(&mut out, self.request_id.as_slice());
        write_bin(&mut out, &self.data);
        out
    }

    pub fn unpack(bytes: &[u8]) -> Result<Self> {
        Self::unpack_with_limit(bytes, usize::MAX)
    }

    pub fn unpack_with_limit(bytes: &[u8], max_data_bytes: usize) -> Result<Self> {
        let mut r = Reader::new(bytes);
        if r.array_header()? != 2 {
            return Err(Error::BadRequest);
        }
        let id = r.bin()?;
        let request_id = AddressHash::from_slice(id).ok_or(Error::BadRequest)?;
        let data = r.bin()?;
        if data.len() > max_data_bytes {
            return Err(Error::CapacityExceeded);
        }
        let data = data.to_vec();
        Ok(Self { request_id, data })
    }

    pub fn pack_value(request_id: AddressHash, packed_value: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        out.push(0x92);
        write_bin(&mut out, request_id.as_slice());
        out.extend_from_slice(packed_value);
        out
    }

    pub fn pack_binary_value(data: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        write_bin(&mut out, data);
        out
    }

    pub fn request_id(bytes: &[u8]) -> Result<AddressHash> {
        let mut reader = Reader::new(bytes);
        if reader.array_header()? != 2 {
            return Err(Error::BadRequest);
        }
        AddressHash::from_slice(reader.bin()?).ok_or(Error::BadRequest)
    }
}

fn write_f64(out: &mut Vec<u8>, v: f64) {
    out.push(0xcb);
    out.extend_from_slice(&v.to_be_bytes());
}

fn write_bin(out: &mut Vec<u8>, b: &[u8]) {
    match b.len() {
        n if n <= u8::MAX as usize => {
            out.push(0xc4);
            out.push(n as u8);
        }
        n if n <= u16::MAX as usize => {
            out.push(0xc5);
            out.extend_from_slice(&(n as u16).to_be_bytes());
        }
        n => {
            out.push(0xc6);
            out.extend_from_slice(&(n as u32).to_be_bytes());
        }
    }
    out.extend_from_slice(b);
}

struct Reader<'a> {
    b: &'a [u8],
    i: usize,
}

impl<'a> Reader<'a> {
    fn new(b: &'a [u8]) -> Self {
        Self { b, i: 0 }
    }

    fn take(&mut self, n: usize) -> Result<&'a [u8]> {
        let end = self.i.checked_add(n).ok_or(Error::BadRequest)?;
        let s = self.b.get(self.i..end).ok_or(Error::BadRequest)?;
        self.i = end;
        Ok(s)
    }

    fn byte(&mut self) -> Result<u8> {
        Ok(self.take(1)?[0])
    }

    fn array_header(&mut self) -> Result<usize> {
        let tag = self.byte()?;
        match tag {
            0x90..=0x9f => Ok((tag & 0x0f) as usize),
            0xdc => {
                let n = self.take(2)?;
                Ok(u16::from_be_bytes([n[0], n[1]]) as usize)
            }
            _ => Err(Error::BadRequest),
        }
    }

    fn f64(&mut self) -> Result<f64> {
        match self.byte()? {
            0xcb => {
                let n = self.take(8)?;
                Ok(f64::from_be_bytes(n.try_into().expect("8 bytes")))
            }
            0xca => {
                let n = self.take(4)?;
                Ok(f32::from_be_bytes(n.try_into().expect("4 bytes")) as f64)
            }
            _ => Err(Error::BadRequest),
        }
    }

    fn bin(&mut self) -> Result<&'a [u8]> {
        let tag = self.byte()?;
        let len = match tag {
            0xc0 => return Ok(&[]),
            0xc4 => self.byte()? as usize,
            0xc5 => {
                let n = self.take(2)?;
                u16::from_be_bytes([n[0], n[1]]) as usize
            }
            0xc6 => {
                let n = self.take(4)?;
                u32::from_be_bytes([n[0], n[1], n[2], n[3]]) as usize
            }
            0xa0..=0xbf => (tag & 0x1f) as usize,
            0xd9 => self.byte()? as usize,
            _ => return Err(Error::BadRequest),
        };
        self.take(len)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn response_body_limit_precedes_copy_and_preserves_byte_profile() {
        for length in [0, 1, 255, 256, 65_535, 65_536] {
            let response = Response::new(AddressHash::from_bytes([7; 16]), vec![9; length]);
            let packed = response.pack();
            assert_eq!(
                Response::unpack_with_limit(&packed, length).unwrap(),
                response
            );
            if length > 0 {
                assert_eq!(
                    Response::unpack_with_limit(&packed, length - 1),
                    Err(Error::CapacityExceeded)
                );
            }
        }
        let mut alternate = vec![0xdc, 0, 2, 0xc6, 0, 0, 0, 16];
        alternate.extend_from_slice(&[7; 16]);
        alternate.extend_from_slice(b"\xa3abc\xff");
        assert_eq!(
            Response::unpack_with_limit(&alternate, 3).unwrap().data,
            b"abc"
        );
        assert_eq!(
            Response::unpack_with_limit(&alternate, 2),
            Err(Error::CapacityExceeded)
        );
        alternate.truncate(24);
        alternate.push(0xc0);
        assert!(
            Response::unpack_with_limit(&alternate, 0)
                .unwrap()
                .data
                .is_empty()
        );
        alternate.pop();
        alternate.extend_from_slice(&[0xc6, 0xff, 0xff, 0xff, 0xff]);
        assert_eq!(
            Response::unpack_with_limit(&alternate, 1),
            Err(Error::BadRequest)
        );
    }

    #[test]
    fn request_round_trips() {
        let r = Request::new(b"/echo", b"ping123".to_vec(), 1784048181.092014);
        let packed = r.pack();
        assert_eq!(Request::unpack(&packed).unwrap(), r);
    }

    #[test]
    fn response_round_trips() {
        let r = Response::new(AddressHash::from_bytes([0xAB; 16]), b"pong".to_vec());
        assert_eq!(Response::unpack(&r.pack()).unwrap(), r);
    }

    #[test]
    fn raw_response_value_preserves_application_messagepack() {
        let id = AddressHash::from_bytes([0xAB; 16]);
        let packed = Response::pack_value(id, &[0x92, 0xc0, 0xc0]);
        assert_eq!(Response::request_id(&packed).unwrap(), id);
        assert_eq!(&packed[19..], &[0x92, 0xc0, 0xc0]);
    }

    #[test]
    fn path_hash_matches_rns() {
        assert_eq!(
            AddressHash::of(b"/echo").to_string(),
            "cb9c1f54d8102d68b7a40c2376e1f0e8",
        );
    }

    #[test]
    fn a_data_less_request_packs_nil() {
        let time = 1784048181.092014;
        let packed = Request::pack_without_data(b"/page/index.mu", time);
        assert_eq!(packed.len(), 1 + 9 + 18 + 1);
        assert_eq!(packed[packed.len() - 1], 0xc0);
        let round = Request::unpack(&packed).unwrap();
        assert!(round.data.is_empty());
        assert_eq!(round, Request::new(b"/page/index.mu", Vec::new(), time));
    }

    #[test]
    fn large_data_uses_bin16() {
        let big = vec![7u8; 1000];
        let r = Request::new(b"/x", big.clone(), 0.0);
        let round = Request::unpack(&r.pack()).unwrap();
        assert_eq!(round.data, big);
    }
}
