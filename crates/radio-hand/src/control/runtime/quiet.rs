use super::{AbSlotStore, ConfigApplier};

#[allow(async_fn_in_trait)]
pub trait QuietWindow {
    type Error;
    type StoreError;
    type ApplyError;
    type Guard<'a>: QuietGuard<Error = Self::Error>
        + AbSlotStore<Error = Self::StoreError>
        + ConfigApplier<Error = Self::ApplyError>
    where
        Self: 'a;

    async fn enter(&mut self) -> Result<Self::Guard<'_>, Self::Error>;
}

#[allow(async_fn_in_trait)]
pub trait QuietGuard {
    type Error;

    fn abort(&mut self);

    async fn finish(&mut self) -> Result<QuietExit, Self::Error>;
}

pub(super) struct ActiveQuietGuard<G: QuietGuard> {
    guard: G,
    armed: bool,
}

impl<G: QuietGuard> ActiveQuietGuard<G> {
    pub(super) fn new(guard: G) -> Self {
        Self { guard, armed: true }
    }

    pub(super) async fn finish(&mut self) -> Result<QuietExit, G::Error> {
        let exit = self.guard.finish().await?;
        self.armed = false;
        Ok(exit)
    }

    pub(super) fn inner_mut(&mut self) -> &mut G {
        &mut self.guard
    }
}

impl<G: QuietGuard> Drop for ActiveQuietGuard<G> {
    fn drop(&mut self) {
        if self.armed {
            self.guard.abort();
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QuietExit {
    Resumed,
    ResetRequired,
}

pub struct LiveOutcome<T> {
    pub(super) value: T,
    pub(super) exit: QuietExit,
}

impl<T> LiveOutcome<T> {
    pub const fn value(&self) -> &T {
        &self.value
    }
    pub fn map<U>(self, f: impl FnOnce(T) -> U) -> LiveOutcome<U> {
        LiveOutcome {
            value: f(self.value),
            exit: self.exit,
        }
    }
    pub fn into_value(self) -> T {
        self.value
    }
    pub const fn exit(&self) -> QuietExit {
        self.exit
    }
}
