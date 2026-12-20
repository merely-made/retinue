#![forbid(unsafe_code)]

#[cfg(feature = "face")]
pub mod face;
pub mod scenario;
pub mod sim;
pub mod trace;

pub use scenario::{Cut, Edge, NodeSpec, Scenario, Send, Timing, Topology};
pub use sim::{SimError, run, run_with};
pub use trace::{NodeState, SCHEMA, Trace};
