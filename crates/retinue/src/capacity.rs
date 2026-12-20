pub mod desktop {
    pub const SENT_HASHES: usize = 1024;

    pub const OWN_ECHO_HASHES: usize = 1024;

    pub const DUPLICATE_HASHES: usize = 1024;
}

pub mod small {
    pub const SENT_HASHES: usize = 32;

    pub const OWN_ECHO_HASHES: usize = 16;

    pub const DUPLICATE_HASHES: usize = 16;
}

#[cfg(feature = "alloc")]
pub mod small_types {
    use super::small;
    use crate::channel::{Buffer, Channel};
    use crate::reliable::ReliableChannel;

    pub const WINDOW: usize = 8;
    pub const QUEUE: usize = 16;
    pub const REORDER: usize = 16;
    pub const READ_BYTES: usize = 8_192;

    pub type SmallChannel = Channel<WINDOW, QUEUE, REORDER>;
    pub type SmallBuffer = Buffer<WINDOW, QUEUE, REORDER, READ_BYTES>;
    pub type SmallReliableChannel =
        ReliableChannel<{ small::SENT_HASHES }, WINDOW, QUEUE, REORDER, READ_BYTES>;
}
