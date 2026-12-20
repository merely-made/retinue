mod write_gate;
pub use write_gate::WriteGate;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinkFault {
    Detached,
}

pub async fn retire_incomplete_write(
    retired: &core::cell::Cell<bool>,
    write: impl core::future::Future<Output = Result<(), LinkFault>>,
) -> Result<(), LinkFault> {
    if retired.replace(true) {
        return Err(LinkFault::Detached);
    }
    let result = write.await;
    if result.is_ok() {
        retired.set(false);
    }
    result
}

#[cfg(test)]
mod write_tests {
    use super::*;
    use core::{
        cell::Cell,
        future::{Future, poll_fn},
        task::Poll,
    };
    use futures::executor::block_on;

    #[test]
    fn partial_failure_and_cancellation_require_reconnect() {
        for cancel in [false, true] {
            let retired = Cell::new(false);
            let sent = Cell::new(0);
            let mut write = core::pin::pin!(retire_incomplete_write(&retired, async {
                sent.set(64);
                if cancel {
                    core::future::pending::<()>().await;
                }
                Err(LinkFault::Detached)
            }));
            block_on(poll_fn(|cx| {
                let polled = write.as_mut().poll(cx);
                if cancel {
                    assert!(polled.is_pending());
                } else {
                    assert_eq!(polled, Poll::Ready(Err(LinkFault::Detached)));
                }
                Poll::Ready(())
            }));
            assert_eq!(sent.get(), 64);
            assert!(retired.get());
            assert_eq!(
                block_on(retire_incomplete_write(&retired, async {
                    panic!("retired session must not send a continuation");
                })),
                Err(LinkFault::Detached)
            );
        }
    }

    #[test]
    fn complete_write_and_observed_reconnect_allow_reuse() {
        let retired = Cell::new(true);
        retired.set(false);
        for _ in 0..2 {
            assert_eq!(
                block_on(retire_incomplete_write(&retired, async { Ok(()) })),
                Ok(())
            );
            assert!(!retired.get());
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Flow {
    Continue,
    Detach,
}

impl Flow {
    pub fn from(result: Result<(), LinkFault>) -> Self {
        match result {
            Ok(()) => Flow::Continue,
            Err(LinkFault::Detached) => Flow::Detach,
        }
    }
}

#[allow(async_fn_in_trait)]
pub trait HostLink {
    fn is_attached(&self) -> bool {
        true
    }

    async fn detached(&mut self) {}

    async fn attached(&mut self);

    async fn read(&mut self, buf: &mut [u8]) -> Result<usize, LinkFault>;

    async fn write_all(&mut self, bytes: &[u8]) -> Result<(), LinkFault>;

    async fn write_diagnostic(&mut self, _bytes: &[u8]) -> Result<(), LinkFault> {
        Err(LinkFault::Detached)
    }
}
