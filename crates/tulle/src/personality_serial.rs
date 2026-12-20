mod error;
mod runtime;
#[cfg(test)]
mod tests;

pub use error::PersonalitySerialError;
pub use runtime::{PersonalityProfile, PersonalitySerialRuntime, TransitionApplied};
