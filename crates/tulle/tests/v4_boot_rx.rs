//! Exercise the actual board adapter without linking ESP hardware drivers.
#![forbid(unsafe_code)]

#[path = "../../../firmware/heltec-v4-phy/src/host/boot_rx.rs"]
mod boot_rx;

use boot_rx::BootRx;
use embedded_io_async::{ErrorType, Read};
use std::{
    collections::VecDeque,
    convert::Infallible,
    future::Future,
    task::{Context, Poll, Waker},
};

struct Input {
    chunks: VecDeque<Vec<u8>>,
    pending_at_end: bool,
}

impl Input {
    fn new(chunks: &[&[u8]]) -> Self {
        Self {
            chunks: chunks.iter().map(|bytes| bytes.to_vec()).collect(),
            pending_at_end: false,
        }
    }
}

impl ErrorType for Input {
    type Error = Infallible;
}
impl Read for Input {
    async fn read(&mut self, out: &mut [u8]) -> Result<usize, Infallible> {
        let Some(mut chunk) = self.chunks.pop_front() else {
            return if self.pending_at_end {
                std::future::pending().await
            } else {
                Ok(0)
            };
        };
        let count = out.len().min(chunk.len());
        out[..count].copy_from_slice(&chunk[..count]);
        chunk.drain(..count);
        if !chunk.is_empty() {
            self.chunks.push_front(chunk);
        }
        Ok(count)
    }
}

async fn drain(rx: &mut BootRx<Input>) -> Vec<u8> {
    let mut restored = Vec::new();
    let mut read = [0; 2];
    loop {
        let count = rx.read(&mut read).await.unwrap();
        if count == 0 {
            return restored;
        }
        restored.extend_from_slice(&read[..count]);
    }
}

#[tokio::test]
async fn permitted_read_only_queries_select_ordinary_service() {
    for name in ["status", "name", "region", "channel", "sync", "ui"] {
        for ending in ["\n", "\r\n"] {
            let bytes = format!("{name}{ending}").into_bytes();
            let mut rx = BootRx::new(Input::new(&[&bytes]));
            assert!(rx.prefetch_query(true).await.unwrap());
            let mut read = [0; 64];
            let count = rx.read(&mut read).await.unwrap();
            assert_eq!(&read[..count], &bytes);
        }
    }
}

/// What stock Reticulum writes on opening an RNode: detect, then firmware, platform and MCU.
const RNS_OPENING: [u8; 13] = [
    0xc0, 0x08, 0x73, 0xc0, 0x50, 0x00, 0xc0, 0x48, 0x00, 0xc0, 0x49, 0x00, 0xc0,
];

#[tokio::test]
async fn an_rnode_detect_selects_ordinary_service_and_is_replayed_whole() {
    for split in 0..RNS_OPENING.len() {
        let (first, rest) = RNS_OPENING.split_at(split);
        let chunks: Vec<&[u8]> = [first, rest]
            .into_iter()
            .filter(|c| !c.is_empty())
            .collect();
        let mut rx = BootRx::new(Input::new(&chunks));
        assert!(rx.prefetch_query(true).await.unwrap(), "split at {split}");
        assert_eq!(drain(&mut rx).await, RNS_OPENING);
    }
    let bytes: Vec<&[u8]> = RNS_OPENING.chunks(1).collect();
    let mut rx = BootRx::new(Input::new(&bytes));
    assert!(rx.prefetch_query(true).await.unwrap(), "byte at a time");
    assert_eq!(drain(&mut rx).await, RNS_OPENING);
}

#[tokio::test]
async fn an_rnode_detect_cannot_bypass_a_pending_claim() {
    let mut rx = BootRx::new(Input::new(&[&RNS_OPENING]));
    assert!(!rx.prefetch_query(false).await.unwrap());
    assert_eq!(drain(&mut rx).await, RNS_OPENING);
}

#[tokio::test]
async fn a_first_owner_frame_keeps_the_claim_window() {
    // Version 1, then the request tag; split so its opening FEND arrives alone.
    let mut rx = BootRx::new(Input::new(&[&[0xc0], &[0x01, 0x01, 0xc0]]));
    assert!(!rx.prefetch_query(true).await.unwrap());
    assert_eq!(drain(&mut rx).await, [0xc0, 0x01, 0x01, 0xc0]);
}

#[tokio::test]
async fn pending_or_unreadable_state_cannot_bypass_physical_presence() {
    let mut rx = BootRx::new(Input::new(&[b"status\n"]));
    assert!(!rx.prefetch_query(false).await.unwrap());
    let mut read = [0; 64];
    let count = rx.read(&mut read).await.unwrap();
    assert_eq!(&read[..count], b"status\n");
}

#[tokio::test]
async fn mutations_binary_frames_and_unknown_data_remain_for_the_real_parser() {
    for bytes in [
        b"name set SB2\n".as_slice(),
        b"channel modem\n",
        b"region us915\n",
        b"?\n",
        &[0xc0, 0x51, 0xdb, 0xdc, 0xc0],
        b"status\nextra",
    ] {
        let mut rx = BootRx::new(Input::new(&[bytes, b"tail"]));
        assert!(!rx.prefetch_query(true).await.unwrap());
        assert_eq!(drain(&mut rx).await, [bytes, b"tail"].concat());
    }
}

#[tokio::test]
async fn fragmented_query_is_recognized_and_replayed_once_before_live_data() {
    let mut rx = BootRx::new(Input::new(&[b"sta", b"tus\r", b"\n", b"live"]));
    assert!(rx.prefetch_query(true).await.unwrap());
    let mut read = [0; 64];
    let count = rx.read(&mut read).await.unwrap();
    assert_eq!(&read[..count], b"status\r\n");
    let count = rx.read(&mut read).await.unwrap();
    assert_eq!(&read[..count], b"live");
}

#[tokio::test]
async fn gesture_winning_during_prefetch_keeps_every_received_byte() {
    let mut input = Input::new(&[b"sta"]);
    input.pending_at_end = true;
    let mut rx = BootRx::new(input);
    {
        let mut future = std::pin::pin!(rx.prefetch_query(true));
        let mut context = Context::from_waker(Waker::noop());
        assert_eq!(future.as_mut().poll(&mut context), Poll::Pending);
    }
    let mut read = [0; 64];
    let count = rx.read(&mut read).await.unwrap();
    assert_eq!(&read[..count], b"sta");
}
