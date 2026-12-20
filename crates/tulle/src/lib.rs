#![forbid(unsafe_code)]

pub mod airtime;
pub mod direct_phy;
#[cfg(feature = "serial-async")]
pub mod direct_phy_serial;
pub mod kiss;
pub mod link;
pub mod lora;
pub mod modem;
#[cfg(feature = "serial-async")]
pub mod observation_serial;
pub mod pacing;
pub mod personality;
#[cfg(feature = "serial-async")]
pub mod personality_serial;
#[cfg(feature = "serial-async")]
pub mod radio_io;
pub mod rnode;
#[cfg(feature = "serial-async")]
pub mod serial;

pub use selvage::observation as observation_wire;
pub use selvage::{PhyProfile, ProfileError, WAKE_BYTE, decode_config_command};
