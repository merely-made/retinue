use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use sha2::{Digest, Sha256};
use tokio::sync::{Notify, mpsc};
use truchman::{
    Bridge, Destination, Key, PrivateKey, SIGNATURE_ED25519, SessionOptions, StreamSession,
};

use crate::hash::AddressHash;
use crate::ifac::Ifac;
use crate::node::InterfaceMode;

use super::dial::synthesize;
use super::iface_policy::IfacePolicy;
use super::interface::InterfaceId;
use super::mtu::HwMtu;
use super::pump::{Framing, Liveness, PumpEnd, carry_live};
use super::runtime::{Endpoint, endpoint_closed, track};
use super::shared::Shared;

pub const I2P_HW_MTU: usize = 1064;
pub const I2P_BITRATE_GUESS: u64 = 256_000;
const KEEPALIVE: &[u8] = &[0x7E, 0x7E];
const ACCEPT_RETRY: Duration = Duration::from_millis(250);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct I2pTimers {
    pub keepalive_after: Duration,
    pub read_idle: Duration,
    pub reconnect_wait: Duration,
    pub client_tunnel_retry: Duration,
    pub server_tunnel_retry: Duration,
}

impl Default for I2pTimers {
    fn default() -> Self {
        Self {
            keepalive_after: Duration::from_secs(10),
            read_idle: Duration::from_secs(110),
            reconnect_wait: Duration::from_secs(15),
            client_tunnel_retry: Duration::from_secs(8),
            server_tunnel_retry: Duration::from_secs(15),
        }
    }
}

impl I2pTimers {
    fn liveness(&self) -> Liveness {
        Liveness {
            keepalive_after: self.keepalive_after,
            keepalive: KEEPALIVE,
            read_idle: self.read_idle,
        }
    }
}

#[derive(Clone, Debug)]
pub struct I2pPeer {
    pub bridge: Bridge,
    pub peer: String,
    pub name: String,
    pub ifac: Option<Ifac>,
    pub session: SessionOptions,
    pub timers: I2pTimers,
    pub fresh_session_per_redial: bool,
}

impl I2pPeer {
    pub fn new(bridge: Bridge, interface: &str, peer: impl Into<String>) -> Self {
        let peer = peer.into();
        Self {
            bridge,
            name: format!("{interface} to {peer}"),
            peer,
            ifac: None,
            session: SessionOptions::default(),
            timers: I2pTimers::default(),
            fresh_session_per_redial: true,
        }
    }

    fn label(&self) -> String {
        format!("I2PInterfacePeer[{}]", self.name)
    }
}

#[derive(Clone, Debug)]
pub struct I2pListen {
    pub bridge: Bridge,
    pub key: PrivateKey,
    pub mode: InterfaceMode,
    pub ifac: Option<Ifac>,
    pub iface: IfacePolicy,
    pub spawned: Option<mpsc::Sender<InterfaceId>>,
    pub session: SessionOptions,
    pub timers: I2pTimers,
}

impl I2pListen {
    pub fn new(bridge: Bridge, key: PrivateKey) -> Self {
        Self {
            bridge,
            key,
            mode: InterfaceMode::Full,
            ifac: None,
            iface: IfacePolicy::default(),
            spawned: None,
            session: SessionOptions::default(),
            timers: I2pTimers::default(),
        }
    }
}

#[derive(Debug)]
pub struct I2pListener {
    destination: Destination,
    stop: Arc<Notify>,
}

impl I2pListener {
    pub fn destination(&self) -> &Destination {
        &self.destination
    }

    pub fn close(&self) {
        self.stop.notify_one();
    }
}

impl Endpoint {
    pub fn attach_i2p_peer(&self, peer: I2pPeer) -> io::Result<InterfaceId> {
        if !self.shared.is_running() {
            return Err(endpoint_closed());
        }
        let attached = self.shared.add_interface(
            I2P_HW_MTU,
            peer.ifac.clone(),
            InterfaceMode::Full,
            false,
            HwMtu::Protocol,
        );
        if !attached.registered {
            return Err(endpoint_closed());
        }
        let (id, online, mut out) = (attached.id, attached.online, attached.outbound);
        self.set_interface_bitrate(id, Some(I2P_BITRATE_GUESS));
        let shared = Arc::clone(&self.shared);
        let started = track(&self.shared, async move {
            let (label, liveness) = (peer.label(), peer.timers.liveness());
            let mut session: Option<StreamSession> = None;
            let mut target: Option<Destination> = None;
            loop {
                if shared.with_iface(id, |_| ()).is_none() {
                    return;
                }
                if !session.as_ref().is_some_and(StreamSession::is_alive) {
                    session =
                        StreamSession::create(peer.bridge, Key::Transient, peer.session.clone())
                            .await
                            .ok();
                }
                if target.is_none()
                    && let Some(live) = &session
                {
                    target = live.resolve(&peer.peer).await.ok();
                }
                let (Some(live), Some(to)) = (&session, &target) else {
                    tokio::time::sleep(peer.timers.client_tunnel_retry).await;
                    continue;
                };
                if let Ok(stream) = live.connect(to).await {
                    let (reader, writer) = stream.into_split();
                    if !online.swap(true, Ordering::AcqRel) {
                        out.discard();
                    }
                    synthesize(&shared, id, &label);
                    let end = carry_live(
                        &shared,
                        id,
                        &online,
                        &mut out,
                        Framing::Hdlc,
                        Some(liveness),
                        reader,
                        writer,
                    )
                    .await;
                    if end == PumpEnd::Closed {
                        return;
                    }
                }
                if peer.fresh_session_per_redial {
                    session = None;
                    target = None;
                }
                tokio::time::sleep(peer.timers.reconnect_wait).await;
            }
        });
        if !started {
            self.shared.forget_interface(id);
            return Err(endpoint_closed());
        }
        Ok(id)
    }

    pub fn listen_i2p(&self, listen: I2pListen) -> io::Result<I2pListener> {
        if !self.shared.is_running() {
            return Err(endpoint_closed());
        }
        let destination = listen.key.destination().clone();
        let stop = Arc::new(Notify::new());
        let (shared, stopped) = (Arc::clone(&self.shared), Arc::clone(&stop));
        let started = track(&self.shared, async move {
            loop {
                let key = Key::Persistent(listen.key.clone());
                let created = tokio::select! {
                    biased;
                    () = stopped.notified() => return,
                    created = StreamSession::create(listen.bridge, key, listen.session.clone()) => created,
                };
                if let Ok(session) = created {
                    loop {
                        let accepted = tokio::select! {
                            biased;
                            () = stopped.notified() => return,
                            () = session.closed() => break,
                            accepted = session.accept() => accepted,
                        };
                        match accepted {
                            Ok((stream, _peer)) => {
                                if !shared.is_running() {
                                    return;
                                }
                                let (id, attached) = spawn(&shared, stream, &listen);
                                if let (true, Some(spawned)) = (attached, &listen.spawned) {
                                    let _ = spawned.try_send(id);
                                }
                            }
                            Err(_) if !session.is_alive() => break,
                            Err(_) => tokio::time::sleep(ACCEPT_RETRY).await,
                        }
                    }
                }
                tokio::select! {
                    biased;
                    () = stopped.notified() => return,
                    () = tokio::time::sleep(listen.timers.server_tunnel_retry) => {}
                }
            }
        });
        if !started {
            return Err(endpoint_closed());
        }
        Ok(I2pListener { destination, stop })
    }
}

fn spawn(
    shared: &Arc<Shared>,
    stream: truchman::Stream,
    listen: &I2pListen,
) -> (InterfaceId, bool) {
    let attached = shared.add_interface(
        I2P_HW_MTU,
        listen.ifac.clone(),
        listen.mode,
        true,
        HwMtu::Protocol,
    );
    let id = attached.id;
    if !attached.registered {
        return (id, false);
    }
    let mut iface = listen.iface;
    iface.bitrate_bps.get_or_insert(I2P_BITRATE_GUESS);
    shared.iface_policies.lock().unwrap().insert(id, iface);
    let (online, mut outbound) = (attached.online, attached.outbound);
    let liveness = listen.timers.liveness();
    let owner = Arc::clone(shared);
    let started = track(shared, async move {
        let (reader, writer) = stream.into_split();
        carry_live(
            &owner,
            id,
            &online,
            &mut outbound,
            Framing::Hdlc,
            Some(liveness),
            reader,
            writer,
        )
        .await;
        owner.forget_interface(id);
    });
    if !started {
        shared.forget_interface(id);
    }
    (id, started)
}

pub fn i2p_keyfile(storage: &Path, name: &str, transport: AddressHash) -> PathBuf {
    let dir = storage.join("i2p");
    let name_hash = Sha256::digest(name.as_bytes());
    let old = dir.join(format!("{}.i2p", hex(&Sha256::digest(name_hash))));
    if old.is_file() {
        return old;
    }
    let mut both = Vec::with_capacity(64);
    both.extend_from_slice(&name_hash);
    both.extend_from_slice(&Sha256::digest(transport.as_slice()));
    dir.join(format!("{}.i2p", hex(&Sha256::digest(&both))))
}

pub async fn load_or_generate_i2p_key(bridge: Bridge, path: &Path) -> io::Result<PrivateKey> {
    match std::fs::read_to_string(path) {
        Ok(text) => Ok(PrivateKey::from_base64(&text)?),
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            let key = bridge.generate(SIGNATURE_ED25519).await?;
            if let Some(dir) = path.parent() {
                std::fs::create_dir_all(dir)?;
            }
            let mut options = std::fs::OpenOptions::new();
            options.write(true).create_new(true);
            #[cfg(unix)]
            std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
            io::Write::write_all(&mut options.open(path)?, key.expose_base64().as_bytes())?;
            Ok(key)
        }
        Err(e) => Err(e),
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}
