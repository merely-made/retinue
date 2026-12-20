use std::net::{Ipv4Addr, SocketAddr};

use crate::{Error, Result};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Bridge {
    addr: SocketAddr,
}

impl Default for Bridge {
    fn default() -> Self {
        Self::new(SocketAddr::from((Ipv4Addr::LOCALHOST, Self::DEFAULT_PORT)))
    }
}

impl Bridge {
    pub const DEFAULT_PORT: u16 = 7656;

    pub fn new(addr: SocketAddr) -> Self {
        Self { addr }
    }

    pub fn from_env() -> Result<Self> {
        match std::env::var("I2P_SAM_ADDRESS") {
            Ok(text) => text
                .parse()
                .map(Self::new)
                .map_err(|_| Error::InvalidInput("I2P_SAM_ADDRESS is not host:port")),
            Err(_) => Ok(Self::default()),
        }
    }

    pub fn addr(&self) -> SocketAddr {
        self.addr
    }
}

#[cfg(feature = "tokio")]
mod commands {
    use super::Bridge;
    use crate::Result;
    use crate::control::Control;
    use crate::dest::{Destination, PrivateKey};
    use crate::proto::{self, Command};

    impl Bridge {
        pub(crate) async fn open(&self) -> Result<Control> {
            Control::open(self.addr).await
        }

        pub async fn generate(&self, signature_type: u16) -> Result<PrivateKey> {
            let mut control = self.open().await?;
            control
                .send(Command::DestGenerate { signature_type })
                .await?;
            proto::dest_reply(&control.read_line().await?)
        }

        pub async fn lookup(&self, name: &str) -> Result<Destination> {
            Command::NamingLookup { name }.line()?;
            let mut control = self.open().await?;
            control.send(Command::NamingLookup { name }).await?;
            proto::naming_reply(&control.read_line().await?)
        }

        pub async fn resolve(&self, peer: &str) -> Result<Destination> {
            match Destination::from_base64(peer) {
                Ok(dest) => Ok(dest),
                Err(_) => self.lookup(peer).await,
            }
        }
    }
}
