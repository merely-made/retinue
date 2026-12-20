use alloc::vec::Vec;

use std::collections::VecDeque;
use std::io;
use std::net::SocketAddr;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

use super::hdlc::{Deframer, frame};
use crate::ifac::Ifac;
use crate::packet::Packet;

#[derive(Debug)]
pub enum RecvError {
    Io(io::Error),
    Wire(crate::Error),
}

impl From<io::Error> for RecvError {
    fn from(e: io::Error) -> Self {
        Self::Io(e)
    }
}

impl core::fmt::Display for RecvError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::Io(e) => write!(f, "interface i/o: {e}"),
            Self::Wire(e) => write!(f, "undecodable packet: {e}"),
        }
    }
}

impl core::error::Error for RecvError {}

pub struct TcpInterface {
    stream: TcpStream,
    deframer: Deframer,
    ifac: Option<Ifac>,
    pending: VecDeque<Vec<u8>>,
}

impl TcpInterface {
    pub async fn connect(addr: SocketAddr) -> io::Result<Self> {
        Ok(Self::from_stream(TcpStream::connect(addr).await?))
    }

    pub async fn connect_with_ifac(addr: SocketAddr, ifac: Ifac) -> io::Result<Self> {
        Ok(Self::from_stream_with_ifac(
            TcpStream::connect(addr).await?,
            ifac,
        ))
    }

    pub fn from_stream(stream: TcpStream) -> Self {
        Self::from_stream_access(stream, None)
    }

    pub fn from_stream_with_ifac(stream: TcpStream, ifac: Ifac) -> Self {
        Self::from_stream_access(stream, Some(ifac))
    }

    fn from_stream_access(stream: TcpStream, ifac: Option<Ifac>) -> Self {
        let _ = stream.set_nodelay(true);
        Self {
            stream,
            deframer: Deframer::new(),
            ifac,
            pending: VecDeque::new(),
        }
    }

    pub fn peer_addr(&self) -> io::Result<SocketAddr> {
        self.stream.peer_addr()
    }

    pub async fn send(&mut self, packet: &Packet) -> io::Result<()> {
        let logical = packet.encode();
        let wire = match &self.ifac {
            Some(ifac) => ifac
                .seal(&logical)
                .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?,
            None => logical,
        };
        self.send_raw(&wire).await
    }

    pub async fn send_raw(&mut self, packet: &[u8]) -> io::Result<()> {
        self.stream.write_all(&frame(packet)).await?;
        self.stream.flush().await
    }

    pub async fn recv_frame(&mut self) -> io::Result<Vec<u8>> {
        loop {
            if let Some(f) = self.pending.pop_front() {
                return Ok(f);
            }
            let mut buf = [0u8; 4096];
            let n = self.stream.read(&mut buf).await?;
            if n == 0 {
                return Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "peer closed the connection",
                ));
            }
            self.pending.extend(self.deframer.push(&buf[..n]));
        }
    }

    pub async fn recv(&mut self) -> Result<Packet, RecvError> {
        let raw = self.recv_frame().await?;
        let logical = match &self.ifac {
            Some(ifac) => ifac.open(&raw).map_err(RecvError::Wire)?,
            None if raw.first().is_some_and(|flags| flags & 0x80 != 0) => {
                return Err(RecvError::Wire(crate::Error::BadIfac));
            }
            None => raw,
        };
        Packet::decode(&logical).map_err(RecvError::Wire)
    }
}

pub struct TcpInterfaceListener {
    listener: TcpListener,
    ifac: Option<Ifac>,
}

impl TcpInterfaceListener {
    pub async fn bind(addr: SocketAddr) -> io::Result<Self> {
        Ok(Self {
            listener: TcpListener::bind(addr).await?,
            ifac: None,
        })
    }

    pub async fn bind_with_ifac(addr: SocketAddr, ifac: Ifac) -> io::Result<Self> {
        Ok(Self {
            listener: TcpListener::bind(addr).await?,
            ifac: Some(ifac),
        })
    }

    pub fn local_addr(&self) -> io::Result<SocketAddr> {
        self.listener.local_addr()
    }

    pub async fn accept(&self) -> io::Result<TcpInterface> {
        let (stream, _) = self.listener.accept().await?;
        Ok(match &self.ifac {
            Some(ifac) => TcpInterface::from_stream_with_ifac(stream, ifac.clone()),
            None => TcpInterface::from_stream(stream),
        })
    }
}
