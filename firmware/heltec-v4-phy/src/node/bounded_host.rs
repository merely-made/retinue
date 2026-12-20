use embassy_time::{Duration, with_timeout};
use radio_hand::link::{HostLink, LinkFault, WriteGate};

pub const HOST_WRITE_BOUND: Duration = Duration::from_millis(100);

pub struct BoundedHost<L> {
    inner: L,
    gate: WriteGate,
}

impl<L: HostLink> BoundedHost<L> {
    pub fn new(inner: L) -> Self {
        Self {
            inner,
            gate: WriteGate::open(),
        }
    }

    fn settle(
        &mut self,
        outcome: Result<Result<(), LinkFault>, embassy_time::TimeoutError>,
    ) -> Result<(), LinkFault> {
        outcome.unwrap_or_else(|_| {
            self.gate.expired();
            Err(LinkFault::Detached)
        })
    }
}

impl<L: HostLink> HostLink for BoundedHost<L> {
    async fn attached(&mut self) {
        self.inner.attached().await
    }

    async fn read(&mut self, buf: &mut [u8]) -> Result<usize, LinkFault> {
        let result = self.inner.read(buf).await;
        if let Ok(length) = result {
            self.gate.heard(length);
        }
        result
    }

    async fn write_all(&mut self, bytes: &[u8]) -> Result<(), LinkFault> {
        if !self.gate.is_open() {
            return Err(LinkFault::Detached);
        }
        let outcome = with_timeout(HOST_WRITE_BOUND, self.inner.write_all(bytes)).await;
        self.settle(outcome)
    }

    async fn write_diagnostic(&mut self, bytes: &[u8]) -> Result<(), LinkFault> {
        if !self.gate.is_open() {
            return Err(LinkFault::Detached);
        }
        let outcome = with_timeout(HOST_WRITE_BOUND, self.inner.write_diagnostic(bytes)).await;
        self.settle(outcome)
    }
}
