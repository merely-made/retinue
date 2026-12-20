use alloc::vec::Vec;

pub const SEQ_MODULUS: u32 = 65536;

pub const STREAM_MSGTYPE: u16 = 0xFF00;

pub const STREAM_ID_MAX: u16 = 0x3FFF;

pub const MAX_DATA_LEN: usize = 423;

pub const MAX_CHUNK_LEN: usize = 16 * 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Envelope {
    pub msgtype: u16,
    pub sequence: u16,
    pub payload: Vec<u8>,
}

impl Envelope {
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(6 + self.payload.len());
        out.extend_from_slice(&self.msgtype.to_be_bytes());
        out.extend_from_slice(&self.sequence.to_be_bytes());
        out.extend_from_slice(&(self.payload.len() as u16).to_be_bytes());
        out.extend_from_slice(&self.payload);
        out
    }

    pub fn decode(bytes: &[u8]) -> Option<Envelope> {
        let msgtype = u16::from_be_bytes(bytes.get(0..2)?.try_into().ok()?);
        let sequence = u16::from_be_bytes(bytes.get(2..4)?.try_into().ok()?);
        let length = u16::from_be_bytes(bytes.get(4..6)?.try_into().ok()?) as usize;
        let payload = bytes.get(6..6 + length)?.to_vec();
        Some(Envelope {
            msgtype,
            sequence,
            payload,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StreamFrame {
    pub stream_id: u16,
    pub eof: bool,
    pub compressed: bool,
    pub data: Vec<u8>,
}

impl StreamFrame {
    const EOF_BIT: u16 = 0x8000;
    const COMPRESSED_BIT: u16 = 0x4000;

    pub fn encode(&self) -> Vec<u8> {
        let mut header = self.stream_id & STREAM_ID_MAX;
        if self.eof {
            header |= Self::EOF_BIT;
        }
        if self.compressed {
            header |= Self::COMPRESSED_BIT;
        }
        let mut out = Vec::with_capacity(2 + self.data.len());
        out.extend_from_slice(&header.to_be_bytes());
        out.extend_from_slice(&self.data);
        out
    }

    pub fn decode(bytes: &[u8]) -> Option<StreamFrame> {
        let header = u16::from_be_bytes(bytes.get(0..2)?.try_into().ok()?);
        Some(StreamFrame {
            stream_id: header & STREAM_ID_MAX,
            eof: header & Self::EOF_BIT != 0,
            compressed: header & Self::COMPRESSED_BIT != 0,
            data: bytes.get(2..)?.to_vec(),
        })
    }
}
