use alloc::string::{String, ToString};

use std::io;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, SocketAddrV4};
use std::time::Duration;

#[cfg(any(feature = "serial", feature = "tulle-radio", feature = "pipe"))]
use crate::ifac::SERIAL_SIZE;
use crate::ifac::STREAM_SIZE;
use crate::iface::udp::{UdpConfig, UdpHandle};

use super::super::dial::TcpClient;
use super::super::interface::InterfaceId;
use super::super::listen::{FlapPolicy, ListenAddr, ListenPolicy, Listener};
use super::super::mtu::HwMtu;
use super::super::runtime::Endpoint;
use super::{InterfaceSettings, Keys, RnsConfigError, RnsInterface};

const BACKBONE_BITRATE_GUESS: u64 = 100_000_000;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IdBeacon {
    pub callsign: String,
    pub interval: Duration,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct UdpCarrier {
    pub listen_ip: Option<Ipv4Addr>,
    pub listen_port: Option<u16>,
    pub forward_ip: Option<Ipv4Addr>,
    pub forward_port: Option<u16>,
    pub device: Option<String>,
}

impl UdpCarrier {
    pub fn config(&self) -> io::Result<UdpConfig> {
        #[cfg(all(feature = "auto", unix))]
        let broadcast = match &self.device {
            Some(device) => UdpConfig::device(device, 0, 0)?.listen.map(|a| *a.ip()),
            None => None,
        };
        #[cfg(not(all(feature = "auto", unix)))]
        let broadcast = match &self.device {
            Some(_) => return Err(io::ErrorKind::Unsupported.into()),
            None => None,
        };
        let addr = |ip: Option<Ipv4Addr>, port| Some(SocketAddrV4::new(ip.or(broadcast)?, port?));
        Ok(UdpConfig {
            listen: addr(self.listen_ip, self.listen_port),
            forward: addr(self.forward_ip, self.forward_port),
            reuse_address: false,
        })
    }
}

#[derive(Clone, Debug)]
#[non_exhaustive]
#[allow(
    clippy::large_enum_variant,
    reason = "a config value, built once per section"
)]
pub enum Carrier {
    TcpClient { client: TcpClient, backbone: bool },
    TcpServer {
        addr: ListenAddr,
        policy: ListenPolicy,
        backbone: bool,
    },
    Udp(UdpCarrier),
    #[cfg(all(feature = "auto", unix))]
    Auto(crate::iface::auto::AutoConfig),
    #[cfg(feature = "serial")]
    Serial(crate::iface::serial::SerialConfig),
    #[cfg(feature = "serial")]
    Kiss {
        port: crate::iface::serial::SerialConfig,
        tnc: crate::iface::kiss::TncConfig,
        beacon: Option<IdBeacon>,
    },
    #[cfg(feature = "serial")]
    Ax25Kiss {
        port: crate::iface::serial::SerialConfig,
        tnc: crate::iface::kiss::TncConfig,
        header: crate::iface::ax25::Ax25Header,
    },
    #[cfg(feature = "tulle-radio")]
    RNode {
        port: tulle::serial::RNodePort,
        config: tulle::rnode::RNodeConfig,
        beacon: Option<IdBeacon>,
    },
    #[cfg(feature = "pipe")]
    Pipe(super::super::pipe::PipeConfig),
    #[cfg(feature = "i2p")]
    I2p(I2pCarrier),
}

#[cfg(feature = "i2p")]
#[derive(Clone, Debug, Default)]
pub struct I2pCarrier {
    pub peers: alloc::vec::Vec<String>,
    pub connectable: bool,
    pub mode: crate::node::InterfaceMode,
    pub ifac: Option<crate::ifac::Ifac>,
    pub iface: super::super::iface_policy::IfacePolicy,
}

#[cfg(feature = "i2p")]
#[derive(Debug)]
#[non_exhaustive]
pub struct I2pAttached {
    pub peers: alloc::vec::Vec<InterfaceId>,
    pub listener: Option<super::super::i2p::I2pListener>,
}

pub(super) fn carrier(kind: &str, keys: &Keys<'_>) -> Result<(Carrier, usize), RnsConfigError> {
    let carrier = match kind {
        "TCPClientInterface" => tcp_client(keys, "target_host", "target_port", false)?,
        "BackboneClientInterface" => backbone_client(keys)?,
        "BackboneInterface" if keys.str("target_host").or(keys.str("remote")).is_some() => {
            backbone_client(keys)?
        }
        "TCPServerInterface" => tcp_server(keys, false)?,
        "BackboneInterface" => tcp_server(keys, true)?,
        "UDPInterface" => udp(keys)?,
        #[cfg(all(feature = "auto", unix))]
        "AutoInterface" => auto(keys)?,
        #[cfg(feature = "serial")]
        "SerialInterface" | "KISSInterface" | "AX25KISSInterface" => {
            return Ok((super::radio::serial(kind, keys)?, SERIAL_SIZE));
        }
        #[cfg(feature = "tulle-radio")]
        "RNodeInterface" => return Ok((super::radio::rnode(keys)?, SERIAL_SIZE)),
        #[cfg(feature = "pipe")]
        "PipeInterface" => return Ok((pipe(keys)?, SERIAL_SIZE)),
        #[cfg(feature = "i2p")]
        "I2PInterface" => i2p(keys)?,
        _ => {
            return Err(RnsConfigError::UnsupportedType {
                interface: keys.name.to_string(),
                kind: kind.to_string(),
            });
        }
    };
    Ok((carrier, STREAM_SIZE))
}

fn backbone_client(keys: &Keys<'_>) -> Result<Carrier, RnsConfigError> {
    let host = if keys.str("remote").is_some() {
        "remote"
    } else {
        "target_host"
    };
    let port = if keys.str("port").is_some() {
        "port"
    } else {
        "target_port"
    };
    tcp_client(keys, host, port, true)
}

fn tcp_client(
    keys: &Keys<'_>,
    host: &str,
    port: &str,
    backbone: bool,
) -> Result<Carrier, RnsConfigError> {
    let target = keys.str(host).ok_or_else(|| keys.missing(host))?;
    let port = keys.int(port)?.ok_or_else(|| keys.missing(port))?;
    let mut client = TcpClient::new(target, port);
    client.kiss_framing = !backbone && keys.bool("kiss_framing")?.unwrap_or(false);
    client.i2p_tunneled = keys.bool("i2p_tunneled")?.unwrap_or(false);
    client.prefer_ipv6 = keys.bool("prefer_ipv6")?.unwrap_or(false);
    if let Some(secs) = keys.int::<u64>("connect_timeout")? {
        client.connect_timeout = Duration::from_secs(secs);
    }
    client.max_reconnect_tries = keys.int("max_reconnect_tries")?;
    if backbone {
        client.hw_mtu = HwMtu::Auto {
            bitrate: BACKBONE_BITRATE_GUESS,
        };
    }
    if let Some(mtu) = keys.int::<usize>("fixed_mtu")?.filter(|&mtu| mtu != 0) {
        client.hw_mtu = HwMtu::Fixed(mtu)
            .checked()
            .map_err(|_| keys.bad("fixed_mtu", &mtu.to_string()))?;
    }
    Ok(Carrier::TcpClient { client, backbone })
}

fn tcp_server(keys: &Keys<'_>, backbone: bool) -> Result<Carrier, RnsConfigError> {
    let port_key = if keys.str("port").is_some() {
        "port"
    } else {
        "listen_port"
    };
    let port = keys
        .int(port_key)?
        .ok_or_else(|| keys.missing("listen_port"))?;
    let prefer_ipv6 = keys.bool("prefer_ipv6")?.unwrap_or(false);
    let ip_key = if backbone && keys.str("listen_on").is_some() {
        "listen_on"
    } else {
        "listen_ip"
    };
    let addr = match (keys.str("device"), keys.str(ip_key)) {
        (Some(device), _) => ListenAddr::Device {
            name: device.to_string(),
            port,
            prefer_ipv6,
        },
        (None, Some(ip)) => match ip.parse::<IpAddr>() {
            Ok(ip) => ListenAddr::Socket(SocketAddr::new(ip, port)),
            Err(_) => ListenAddr::Host {
                name: ip.to_string(),
                port,
                prefer_ipv6,
            },
        },
        (None, None) => return Err(keys.missing("listen_ip")),
    };
    let flap = if backbone && keys.bool("block_fast_flapping")?.unwrap_or(true) {
        let defaults = FlapPolicy::default();
        Some(FlapPolicy {
            threshold: keys
                .duration("fast_flapping_threshold", 1.0)?
                .unwrap_or(defaults.threshold),
            grace: keys.int("fast_flapping_grace")?.unwrap_or(defaults.grace),
            block: keys
                .duration("fast_flapping_block_time", 60.0)?
                .unwrap_or(defaults.block),
        })
    } else {
        None
    };
    let policy = ListenPolicy {
        i2p_tunneled: keys.bool("i2p_tunneled")?.unwrap_or(false),
        flap,
        hw_mtu: backbone.then_some(HwMtu::Auto {
            bitrate: BACKBONE_BITRATE_GUESS,
        }),
        ..ListenPolicy::default()
    };
    Ok(Carrier::TcpServer {
        addr,
        policy,
        backbone,
    })
}

fn udp(keys: &Keys<'_>) -> Result<Carrier, RnsConfigError> {
    let ip = |key| keys.parsed(key, |v: &str| v.trim().parse::<Ipv4Addr>().ok());
    let port = keys.int::<u16>("port")?;
    Ok(Carrier::Udp(UdpCarrier {
        listen_ip: ip("listen_ip")?,
        listen_port: keys.int("listen_port")?.or(port),
        forward_ip: ip("forward_ip")?,
        forward_port: keys.int("forward_port")?.or(port),
        device: keys.str("device").map(ToString::to_string),
    }))
}

#[cfg(all(feature = "auto", unix))]
fn auto(keys: &Keys<'_>) -> Result<Carrier, RnsConfigError> {
    use crate::auto::{AddrType, Scope};
    use crate::iface::auto::AutoConfig;
    let mut cfg = AutoConfig::default();
    if let Some(group) = keys.str("group_id") {
        cfg.group_id = group.as_bytes().to_vec();
    }
    if let Some(scope) = keys.parsed("discovery_scope", Scope::from_config)? {
        cfg.scope = scope;
    }
    if let Some(kind) = keys.str("multicast_address_type") {
        cfg.addr_type = AddrType::from_config(kind);
    }
    if let Some(port) = keys.int("discovery_port")? {
        cfg.discovery_port = port;
    }
    if let Some(port) = keys.int("data_port")? {
        cfg.data_port = port;
    }
    if let Some(devices) = keys.str("devices") {
        cfg.devices = super::syntax::list(devices);
    }
    if let Some(devices) = keys.str("ignored_devices") {
        cfg.ignored_devices = super::syntax::list(devices);
    }
    Ok(Carrier::Auto(cfg))
}

#[cfg(feature = "pipe")]
fn pipe(keys: &Keys<'_>) -> Result<Carrier, RnsConfigError> {
    use super::super::pipe::PipeConfig;
    let command = keys.str("command").ok_or_else(|| keys.missing("command"))?;
    let argv = super::syntax::shell_words(command)
        .filter(|words| !words.is_empty())
        .ok_or_else(|| keys.bad("command", command))?;
    let mut cfg = PipeConfig::new(argv.into_iter().map(Into::into).collect());
    if let Some(delay) = keys.duration("respawn_delay", 1.0)? {
        cfg.respawn_delay = delay;
    }
    Ok(Carrier::Pipe(cfg))
}

#[cfg(feature = "i2p")]
fn i2p(keys: &Keys<'_>) -> Result<Carrier, RnsConfigError> {
    Ok(Carrier::I2p(I2pCarrier {
        peers: keys
            .str("peers")
            .map(super::syntax::list)
            .unwrap_or_default(),
        connectable: keys.bool("connectable")?.unwrap_or(false),
        ..I2pCarrier::default()
    }))
}

impl Carrier {
    pub(super) fn with_settings(mut self, settings: &InterfaceSettings) -> Self {
        match &mut self {
            Self::TcpClient { client, .. } => {
                client.ifac = settings.ifac.clone();
                if let (HwMtu::Auto { .. }, Some(bitrate)) = (client.hw_mtu, settings.bitrate) {
                    client.hw_mtu = HwMtu::Auto { bitrate };
                }
            }
            Self::TcpServer { policy, .. } => {
                policy.mode = settings.mode;
                policy.ifac = settings.ifac.clone();
                policy.iface = settings.iface_policy();
                if let Some(bitrate) = settings.bitrate {
                    policy.hw_mtu = Some(HwMtu::Auto { bitrate });
                }
            }
            #[cfg(all(feature = "auto", unix))]
            Self::Auto(cfg) => {
                cfg.ifac = settings.ifac.clone();
                cfg.mode = settings.mode;
                cfg.policy = settings.iface_policy();
            }
            #[cfg(feature = "pipe")]
            Self::Pipe(cfg) => cfg.ifac = settings.ifac.clone(),
            #[cfg(feature = "i2p")]
            Self::I2p(cfg) => {
                cfg.ifac = settings.ifac.clone();
                cfg.mode = settings.mode;
                cfg.iface = settings.iface_policy();
            }
            _ => {}
        }
        self
    }
}

#[derive(Debug)]
#[non_exhaustive]
pub enum RnsAttached {
    Interface(InterfaceId),
    Listener(Listener),
    Udp(UdpHandle),
}

impl Endpoint {
    pub async fn attach_rns_interface(&self, section: &RnsInterface) -> io::Result<RnsAttached> {
        let unsupported = |why: &str| io::Error::new(io::ErrorKind::Unsupported, why.to_string());
        let id = match &section.carrier {
            Carrier::TcpClient { client, .. } => self.attach_tcp(client.clone()).await?,
            Carrier::TcpServer { addr, policy, .. } => {
                return Ok(RnsAttached::Listener(
                    self.listen_on(addr.clone(), policy.clone()).await?,
                ));
            }
            Carrier::Udp(udp) => {
                let handle = self
                    .attach_udp(udp.config()?, section.settings.ifac.clone())
                    .await?;
                self.apply_interface_settings(handle.id, &section.settings);
                return Ok(RnsAttached::Udp(handle));
            }
            #[cfg(feature = "pipe")]
            Carrier::Pipe(cfg) => self.attach_pipe(cfg.clone()).await?,
            #[cfg(feature = "serial")]
            Carrier::Serial(_) | Carrier::Kiss { .. } | Carrier::Ax25Kiss { .. } => {
                self.attach_serial_section(section)?
            }
            #[allow(unreachable_patterns)]
            _ => return Err(unsupported("attach this carrier with its own API")),
        };
        self.apply_interface_settings(id, &section.settings);
        Ok(RnsAttached::Interface(id))
    }

    #[cfg(feature = "i2p")]
    pub async fn attach_i2p_section(
        &self,
        section: &RnsInterface,
        bridge: truchman::Bridge,
        storage: &std::path::Path,
    ) -> io::Result<I2pAttached> {
        use super::super::i2p::{I2pListen, I2pPeer, i2p_keyfile, load_or_generate_i2p_key};
        let Carrier::I2p(cfg) = &section.carrier else {
            return Err(io::ErrorKind::InvalidInput.into());
        };
        let listener = if cfg.connectable {
            let path = i2p_keyfile(storage, &section.name, self.shared.identity.hash());
            let mut listen = I2pListen::new(bridge, load_or_generate_i2p_key(bridge, &path).await?);
            listen.mode = cfg.mode;
            listen.ifac = cfg.ifac.clone();
            listen.iface = cfg.iface;
            Some(self.listen_i2p(listen)?)
        } else {
            None
        };
        let mut peers = alloc::vec::Vec::with_capacity(cfg.peers.len());
        for target in &cfg.peers {
            let mut peer = I2pPeer::new(bridge, &section.name, target.clone());
            peer.ifac = cfg.ifac.clone();
            peers.push(self.attach_i2p_peer(peer)?);
        }
        Ok(I2pAttached { peers, listener })
    }

    #[cfg(feature = "serial")]
    fn attach_serial_section(&self, section: &RnsInterface) -> io::Result<InterfaceId> {
        use crate::iface::beacon::Beacon;
        use crate::iface::kiss::KissTnc;
        use crate::iface::serial::{self, Framing};
        let (port, framing) = match &section.carrier {
            Carrier::Serial(port) => (port, Framing::Hdlc),
            Carrier::Kiss { port, tnc, beacon } => {
                let beacon = beacon
                    .as_ref()
                    .map(|b| Beacon::kiss(b.callsign.as_bytes(), b.interval));
                (port, Framing::Kiss(KissTnc::new(*tnc, beacon)))
            }
            Carrier::Ax25Kiss { port, tnc, header } => (port, Framing::ax25(*header, *tnc)),
            _ => return Err(io::ErrorKind::InvalidInput.into()),
        };
        let carrier = serial::attach(self, port.clone(), framing, section.settings.ifac.clone())?;
        if !super::super::runtime::track(&self.shared, carrier.run) {
            return Err(super::super::runtime::endpoint_closed());
        }
        Ok(carrier.id)
    }
}
