use alloc::collections::VecDeque;
use alloc::vec::Vec;

use super::{
    Channel, ChannelError, Envelope, MAX_CHUNK_LEN, MAX_DATA_LEN, REORDER_MAX, STREAM_ID_MAX,
    STREAM_MSGTYPE, StreamFrame,
};

pub const DEFAULT_CHUNK: usize = MAX_DATA_LEN;

pub const DEFAULT_DECODED_FRAME_LIMIT: usize = 65_536;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StreamDecodeError {
    UnsupportedCompression,
    InvalidCompression,
    DecodedFrameLimitExceeded { limit: usize },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StreamDecodeLimitError {
    InvalidLimit,
}

pub struct Buffer<
    const WINDOW: usize = 64,
    const QUEUE: usize = 256,
    const REORDER: usize = REORDER_MAX,
    const READ_BYTES: usize = 65_536,
> {
    channel: Channel<WINDOW, QUEUE, REORDER>,
    max_chunk: usize,
    send_stream_id: u16,
    recv_stream_id: u16,
    pub(super) read_buf: VecDeque<u8>,
    pending_frame: Option<(Vec<u8>, usize)>,
    recv_eof: bool,
    decoded_frame_limit: usize,
    receive_error: Option<StreamDecodeError>,
}

impl<const WINDOW: usize, const QUEUE: usize, const REORDER: usize, const READ_BYTES: usize> Default
    for Buffer<WINDOW, QUEUE, REORDER, READ_BYTES>
{
    fn default() -> Self {
        Self::new()
    }
}

impl<const WINDOW: usize, const QUEUE: usize, const REORDER: usize, const READ_BYTES: usize>
    Buffer<WINDOW, QUEUE, REORDER, READ_BYTES>
{
    pub fn new() -> Self {
        Self::with_channel(Channel::new(STREAM_MSGTYPE), DEFAULT_CHUNK)
    }

    pub fn with_max_chunk(max_chunk: usize) -> Self {
        Self::with_channel(Channel::new(STREAM_MSGTYPE), max_chunk)
    }

    pub fn with_initial_rtt(initial_rtt: u64) -> Self {
        Self::with_channel(
            Channel::with_initial_rtt(STREAM_MSGTYPE, initial_rtt),
            DEFAULT_CHUNK,
        )
    }

    pub fn with_initial_rtt_and_max_window(initial_rtt: u64, max_window: u32) -> Self {
        Self::with_policy(initial_rtt, max_window, DEFAULT_CHUNK)
    }

    pub fn with_policy(initial_rtt: u64, max_window: u32, max_chunk: usize) -> Self {
        Self::with_channel(
            Channel::with_initial_rtt_and_max_window(STREAM_MSGTYPE, initial_rtt, max_window),
            max_chunk,
        )
    }

    pub fn with_channel(channel: Channel<WINDOW, QUEUE, REORDER>, max_chunk: usize) -> Self {
        Self::with_streams(channel, max_chunk, 0, 0)
    }

    pub fn with_streams(
        channel: Channel<WINDOW, QUEUE, REORDER>,
        max_chunk: usize,
        send_stream_id: u16,
        recv_stream_id: u16,
    ) -> Self {
        Self {
            channel,
            max_chunk: max_chunk.clamp(1, MAX_CHUNK_LEN),
            send_stream_id: send_stream_id & STREAM_ID_MAX,
            recv_stream_id: recv_stream_id & STREAM_ID_MAX,
            read_buf: VecDeque::new(),
            pending_frame: None,
            recv_eof: false,
            decoded_frame_limit: DEFAULT_DECODED_FRAME_LIMIT,
            receive_error: None,
        }
    }

    pub fn set_decoded_frame_limit(&mut self, limit: usize) -> Result<(), StreamDecodeLimitError> {
        if limit == 0 || limit >= isize::MAX as usize {
            return Err(StreamDecodeLimitError::InvalidLimit);
        }
        self.decoded_frame_limit = limit;
        Ok(())
    }

    pub fn decoded_frame_limit(&self) -> usize {
        self.decoded_frame_limit
    }

    #[must_use]
    pub fn write(&mut self, bytes: &[u8]) -> usize {
        let mut accepted = 0;
        for chunk in bytes.chunks(self.max_chunk) {
            if self.send_frame(chunk.to_vec(), false).is_err() {
                break;
            }
            accepted += chunk.len();
        }
        accepted
    }

    pub fn finish(&mut self) -> bool {
        self.send_frame(Vec::new(), true).is_ok()
    }

    fn send_frame(&mut self, data: Vec<u8>, eof: bool) -> Result<(), ()> {
        let frame = StreamFrame {
            stream_id: self.send_stream_id,
            eof,
            compressed: false,
            data,
        };
        self.channel.send(frame.encode()).map_err(|_| ())
    }

    pub fn read(&mut self, out: &mut [u8]) -> usize {
        self.fill();
        let n = out.len().min(self.read_buf.len());
        for slot in out.iter_mut().take(n) {
            *slot = self.read_buf.pop_front().expect("len checked");
        }
        n
    }

    pub fn read_available(&mut self) -> Vec<u8> {
        self.fill();
        self.read_buf.drain(..).collect()
    }

    fn decompressed(&self, data: &[u8]) -> Result<Vec<u8>, StreamDecodeError> {
        #[cfg(feature = "compression")]
        {
            crate::resource::decompress_bounded(data, self.decoded_frame_limit).map_err(|e| match e
            {
                crate::resource::BoundedDecompressError::InvalidData => {
                    StreamDecodeError::InvalidCompression
                }
                crate::resource::BoundedDecompressError::LimitExceeded => {
                    StreamDecodeError::DecodedFrameLimitExceeded {
                        limit: self.decoded_frame_limit,
                    }
                }
            })
        }
        #[cfg(not(feature = "compression"))]
        {
            let _ = data;
            Err(StreamDecodeError::UnsupportedCompression)
        }
    }

    fn fill(&mut self) {
        if self.receive_error.is_some() {
            return;
        }
        while self.read_buf.len() < READ_BYTES {
            if let Some((data, cursor)) = &mut self.pending_frame {
                let count = (READ_BYTES - self.read_buf.len()).min(data.len() - *cursor);
                self.read_buf
                    .extend(data[*cursor..*cursor + count].iter().copied());
                *cursor += count;
                if *cursor == data.len() {
                    self.pending_frame = None;
                }
                continue;
            }
            let Some((msgtype, msg)) = self.channel.recv_message() else {
                break;
            };
            if msgtype != STREAM_MSGTYPE {
                continue;
            }
            let Some(frame) = StreamFrame::decode(&msg) else {
                continue;
            };
            if frame.stream_id != self.recv_stream_id {
                continue;
            }
            let data = if frame.compressed {
                match self.decompressed(&frame.data) {
                    Ok(data) => Some(data),
                    Err(error) => {
                        self.receive_error = Some(error);
                        break;
                    }
                }
            } else {
                Some(frame.data)
            };
            if let Some(data) = data.filter(|data| !data.is_empty()) {
                self.pending_frame = Some((data, 0));
            }
            if frame.eof {
                self.recv_eof = true;
            }
        }
    }

    pub fn recv_finished(&mut self) -> bool {
        self.fill();
        self.receive_error.is_none()
            && self.recv_eof
            && self.read_buf.is_empty()
            && self.pending_frame.is_none()
    }

    pub fn receive_error(&mut self) -> Option<StreamDecodeError> {
        self.fill();
        self.receive_error
    }

    pub fn had_unsupported_frame(&self) -> bool {
        self.receive_error.is_some()
    }

    pub fn poll_transmit(&mut self, now: u64) -> Vec<Envelope> {
        self.channel.poll_transmit(now)
    }

    #[must_use]
    pub fn handle(&mut self, envelope: Envelope) -> bool {
        if self.receive_error.is_some() {
            return false;
        }
        self.channel.handle(envelope)
    }

    pub fn on_proof(&mut self, sequence: u16, now: u64) {
        self.channel.on_proof(sequence, now);
    }

    pub fn window(&self) -> u32 {
        self.channel.window()
    }

    pub fn rtt(&self) -> u64 {
        self.channel.rtt()
    }

    pub fn set_initial_rtt(&mut self, rtt: u64) {
        self.channel.set_initial_rtt(rtt);
    }

    pub fn set_max_tries(&mut self, tries: u8) {
        self.channel.set_max_tries(tries);
    }

    pub fn channel_error(&self) -> Option<ChannelError> {
        self.channel.error()
    }

    pub fn send_idle(&self) -> bool {
        self.channel.send_idle()
    }
}
