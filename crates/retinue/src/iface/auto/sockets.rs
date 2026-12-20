use std::io;
use std::net::{Ipv6Addr, SocketAddr, SocketAddrV6};

use socket2::{Domain, Protocol, Socket, Type};
use tokio::net::UdpSocket;

pub fn scoped(addr: Ipv6Addr, port: u16, index: u32) -> SocketAddrV6 {
    let s = addr.segments()[0];
    let link = s & 0xffc0 == 0xfe80 || (s & 0xff00 == 0xff00 && s & 0x000f == 0x2);
    SocketAddrV6::new(addr, port, 0, if link { index } else { 0 })
}

fn udp6(reuse: bool) -> io::Result<Socket> {
    let socket = Socket::new(Domain::IPV6, Type::DGRAM, Some(Protocol::UDP))?;
    if reuse {
        socket.set_reuse_address(true)?;
        socket.set_reuse_port(true)?;
    }
    socket.set_nonblocking(true)?;
    Ok(socket)
}

fn bound(socket: Socket, at: SocketAddrV6) -> io::Result<UdpSocket> {
    socket.bind(&SocketAddr::V6(at).into())?;
    UdpSocket::from_std(socket.into())
}

pub fn multicast(group: Ipv6Addr, index: u32, port: u16) -> io::Result<UdpSocket> {
    let socket = udp6(true)?;
    socket.set_multicast_if_v6(index)?;
    socket.join_multicast_v6(&group, index)?;
    bound(socket, scoped(group, port, index))
}

pub fn unicast_discovery(link_local: Ipv6Addr, index: u32, port: u16) -> io::Result<UdpSocket> {
    bound(udp6(true)?, scoped(link_local, port, index))
}

pub fn data(link_local: Ipv6Addr, index: u32, port: u16) -> io::Result<UdpSocket> {
    let socket = udp6(false)?;
    socket.set_multicast_if_v6(index)?;
    bound(socket, scoped(link_local, port, index))
}

#[derive(Debug)]
pub(super) struct Sockets {
    pub multicast: UdpSocket,
    pub unicast: UdpSocket,
    pub data: std::sync::Arc<UdpSocket>,
}

impl Sockets {
    pub fn open(
        group: Ipv6Addr,
        link_local: Ipv6Addr,
        index: u32,
        discovery_port: u16,
        data_port: u16,
    ) -> io::Result<Self> {
        let data = data(link_local, index, data_port).map_err(|e| match e.kind() {
            io::ErrorKind::AddrInUse => io::Error::new(
                e.kind(),
                alloc::format!(
                    "AutoInterface data port {data_port} on [{link_local}] is taken, most likely \
                     by another Reticulum instance (rnsd) with an AutoInterface; two instances \
                     on one host share a link-local and can never peer"
                ),
            ),
            _ => e,
        })?;
        Ok(Self {
            multicast: multicast(group, index, discovery_port)?,
            unicast: unicast_discovery(link_local, index, discovery_port + 1)?,
            data: std::sync::Arc::new(data),
        })
    }
}
