use alloc::format;
use alloc::string::ToString;

use std::io;

use crate::resource_transfer::{SegmentedReceiver, SegmentedSender};

fn resource_receive_failure(error: crate::Error) -> io::Error {
    let kind = match error {
        crate::Error::MultiSegmentResource => io::ErrorKind::Unsupported,
        crate::Error::ResourceRejected => io::ErrorKind::PermissionDenied,
        crate::Error::ResourceTimedOut => io::ErrorKind::TimedOut,
        _ => io::ErrorKind::InvalidData,
    };
    io::Error::new(kind, error)
}

pub(super) fn publish_timed_out<D: AsRef<[u8]>>(
    sender: &SegmentedSender<D>,
    awaiting_proof: bool,
) -> io::Error {
    let message = if awaiting_proof {
        "resource proof never arrived".to_string()
    } else if sender.served_parts() > 0 {
        format!(
            "resource publish timed out after serving {} requested part(s)",
            sender.served_parts()
        )
    } else if sender.has_started() {
        "resource publish timed out after receiver request matched no parts".to_string()
    } else {
        return io::Error::new(io::ErrorKind::TimedOut, ResourceNeverRequested);
    };
    io::Error::new(io::ErrorKind::TimedOut, message)
}

#[derive(Debug)]
pub struct ResourceNeverRequested;

impl core::fmt::Display for ResourceNeverRequested {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str("resource publish timed out before receiver request")
    }
}

impl std::error::Error for ResourceNeverRequested {}

pub fn is_resource_never_requested(error: &io::Error) -> bool {
    error
        .get_ref()
        .is_some_and(|inner| inner.is::<ResourceNeverRequested>())
}

pub(super) fn resource_receive_ended(receiver: &SegmentedReceiver) -> io::Result<()> {
    if let Some(error) = receiver.failure() {
        Err(resource_receive_failure(error))
    } else if receiver.is_canceled() {
        Err(io::Error::new(
            io::ErrorKind::ConnectionAborted,
            "resource canceled by sender",
        ))
    } else {
        Ok(())
    }
}
