mod buffer;
mod recv;
mod send;
mod state;
mod window;
mod wire;

#[cfg(test)]
mod tests;

pub use buffer::{
    Buffer, DEFAULT_CHUNK, DEFAULT_DECODED_FRAME_LIMIT, StreamDecodeError, StreamDecodeLimitError,
};
pub use state::{Channel, ChannelError, REORDER_MAX};
pub use window::{
    DEFAULT_MAX_TRIES, DEFAULT_RETX_TIMEOUT, WINDOW_FLEXIBILITY, WINDOW_INITIAL, WINDOW_MAX,
    WINDOW_MIN,
};
pub use wire::{
    Envelope, MAX_CHUNK_LEN, MAX_DATA_LEN, SEQ_MODULUS, STREAM_ID_MAX, STREAM_MSGTYPE, StreamFrame,
};
