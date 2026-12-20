#![forbid(unsafe_code)]

mod cadence;
#[cfg(any(test, feature = "fixture"))]
mod fixture;
mod projection;
mod seal;
#[cfg(feature = "serve")]
mod serve;
mod station;
mod viewer;

pub use cadence::{CADENCE_FIELD, CADENCE_INTENT, CADENCE_SCHEMA, Cadence};
pub use seal::{READING_CONTEXT, ReadingSigner, SealError, SignedReading};
#[cfg(feature = "serve")]
pub use serve::{Offer, ServeError, offering, serve, viewer_name};
pub use station::{
    Approved, BoardId, ConfigError, Measure, NotWaiting, Pending, Reading, RecordError, RequestId,
    StationConfig, StationRoute,
};
pub use viewer::Viewer;

#[cfg(test)]
mod tests;
