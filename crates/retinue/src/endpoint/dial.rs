use alloc::string::{String, ToString};
use alloc::vec::Vec;

use std::io;
use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use tokio::net::{TcpStream, lookup_host};

use crate::identity::PrivateIdentity;
use crate::ifac::Ifac;
use crate::node::InterfaceMode;

use super::interface::{InterfaceId, QueueAdmission};
use super::mtu::HwMtu;
use super::pump::{Framing, PumpEnd, carry_tcp};
use super::queue::TrafficClass;
use super::runtime::{Endpoint, endpoint_closed, track};
use super::sockopt;
use super::tunnel::synthesis;

pub(super) const TCP_BITRATE_GUESS: u64 = 10_000_000;

#[derive(Clone, Debug)]
pub struct TcpClient {
    pub host: String,
    pub port: u16,
    pub ifac: Option<Ifac>,
    pub i2p_tunneled: bool,
    pub prefer_ipv6: bool,
    pub connect_timeout: Duration,
    pub reconnect_wait: Duration,
    pub max_reconnect_tries: Option<u32>,
    pub kiss_framing: bool,
    pub hw_mtu: HwMtu,
}

impl TcpClient {
    pub fn new(host: impl Into<String>, port: u16) -> Self {
        Self {
            host: host.into(),
            port,
            ifac: None,
            i2p_tunneled: false,
            prefer_ipv6: false,
            connect_timeout: Duration::from_secs(5),
            reconnect_wait: Duration::from_secs(5),
            max_reconnect_tries: None,
            kiss_framing: false,
            hw_mtu: HwMtu::Auto {
                bitrate: TCP_BITRATE_GUESS,
            },
        }
    }

    fn label(&self) -> String {
        alloc::format!("TCPClientInterface[{}:{}]", self.host, self.port)
    }
}

pub(super) fn synthesize(shared: &super::shared::Shared, id: InterfaceId, label: &str) {
    let pkt = synthesis(&shared.identity, label);
    if shared.push_to(id, pkt, TrafficClass::Control) == QueueAdmission::Queued {
        shared
            .routing_stats
            .tunnels_synthesized
            .fetch_add(1, Ordering::Relaxed);
    }
}

impl Endpoint {
    pub async fn connect(addr: SocketAddr, identity: PrivateIdentity) -> io::Result<Self> {
        let ep = Self::new(identity);
        ep.attach_tcp_client(addr).await?;
        Ok(ep)
    }

    pub async fn attach_tcp(&self, client: TcpClient) -> io::Result<InterfaceId> {
        if !self.shared.is_running() {
            return Err(endpoint_closed());
        }
        client.hw_mtu.checked()?;
        let first = dial(&client).await.ok();
        self.supervise(client, first)
    }

    pub async fn attach_tcp_client(&self, addr: SocketAddr) -> io::Result<InterfaceId> {
        self.attach_tcp_client_access(addr, None).await
    }

    pub async fn attach_tcp_client_with_ifac(
        &self,
        addr: SocketAddr,
        ifac: Ifac,
    ) -> io::Result<InterfaceId> {
        self.attach_tcp_client_access(addr, Some(ifac)).await
    }

    async fn attach_tcp_client_access(
        &self,
        addr: SocketAddr,
        ifac: Option<Ifac>,
    ) -> io::Result<InterfaceId> {
        if !self.shared.is_running() {
            return Err(endpoint_closed());
        }
        let client = TcpClient {
            ifac,
            ..TcpClient::new(addr.ip().to_string(), addr.port())
        };
        let first = dial(&client).await?;
        self.supervise(client, Some(first))
    }

    fn supervise(
        &self,
        client: TcpClient,
        mut stream: Option<TcpStream>,
    ) -> io::Result<InterfaceId> {
        let attached = self.shared.add_interface(
            usize::MAX,
            client.ifac.clone(),
            InterfaceMode::Full,
            stream.is_some(),
            client.hw_mtu,
        );
        let framing = if client.kiss_framing {
            Framing::Kiss
        } else {
            Framing::Hdlc
        };
        if !attached.registered {
            return Err(endpoint_closed());
        }
        let (id, online, mut outbound) = (attached.id, attached.online, attached.outbound);
        let shared = Arc::clone(&self.shared);
        let label = client.label();
        let started = track(&self.shared, async move {
            let mut tries = 0u32;
            loop {
                if let Some(connected) = stream.take() {
                    tries = 0;
                    if !client.kiss_framing {
                        if !online.swap(true, Ordering::AcqRel) {
                            outbound.discard();
                        }
                        synthesize(&shared, id, &label);
                    }
                    if carry_tcp(&shared, id, &online, &mut outbound, connected, framing).await
                        == PumpEnd::Closed
                    {
                        return;
                    }
                }
                tokio::time::sleep(client.reconnect_wait).await;
                if shared.with_iface(id, |_| ()).is_none() {
                    return;
                }
                tries += 1;
                if client.max_reconnect_tries.is_some_and(|max| tries > max) {
                    shared.forget_interface(id);
                    return;
                }
                stream = dial(&client).await.ok();
            }
        });
        if !started {
            self.shared.forget_interface(id);
            return Err(endpoint_closed());
        }
        Ok(id)
    }
}

async fn dial(client: &TcpClient) -> io::Result<TcpStream> {
    let attempt = async {
        let addrs: Vec<SocketAddr> = lookup_host((client.host.as_str(), client.port))
            .await?
            .collect();
        let addr = addrs
            .iter()
            .find(|addr| addr.is_ipv6() == client.prefer_ipv6)
            .or(addrs.first())
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "host has no address"))?;
        TcpStream::connect(*addr).await
    };
    let stream = tokio::time::timeout(client.connect_timeout, attempt)
        .await
        .map_err(|_| io::Error::from(io::ErrorKind::TimedOut))??;
    let _ = sockopt::tune(&stream, client.i2p_tunneled);
    Ok(stream)
}
