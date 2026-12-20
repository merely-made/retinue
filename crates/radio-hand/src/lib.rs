#![no_std]
#![deny(unsafe_code)]
#![deny(unsafe_op_in_unsafe_fn)]

#[cfg(test)]
extern crate std;

pub mod announce_reservation;
pub mod applied;
pub mod board_status;
#[cfg(feature = "radio")]
pub mod channel;
pub mod control;
#[cfg(feature = "radio")]
pub mod dispatch;
#[cfg(feature = "radio")]
pub mod executive;
pub mod front_end;
pub mod gnss;
#[cfg(feature = "node")]
pub mod heap;
pub mod link;
#[cfg(feature = "replay")]
pub mod node_echo;
#[cfg(feature = "replay")]
pub mod node_relay;
pub mod observation;
pub mod phy;
pub mod profiles;
#[cfg(feature = "replay")]
pub mod replay;
#[cfg(feature = "replay")]
pub mod retinue_carrier;
pub mod rnode;
pub mod scheduler;
#[cfg(feature = "radio")]
pub mod service;
pub mod settings;
pub mod work;

pub use seneschal::{region, store};
