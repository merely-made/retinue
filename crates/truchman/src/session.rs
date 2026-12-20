use tokio::io::AsyncWriteExt;
use tokio::sync::{mpsc, oneshot, watch};
use tokio::task::JoinHandle;

use crate::bridge::Bridge;
use crate::dest::{Destination, PrivateKey};
use crate::proto::{self, Command, Key, SessionOptions};
use crate::stream::Stream;
use crate::{Error, Result};

#[derive(Debug)]
pub struct StreamSession {
    bridge: Bridge,
    id: String,
    key: PrivateKey,
    alive: watch::Receiver<bool>,
    lookups: mpsc::UnboundedSender<Lookup>,
    control: JoinHandle<()>,
}

type Lookup = (String, oneshot::Sender<Result<Destination>>);

impl StreamSession {
    pub async fn create(bridge: Bridge, key: Key, options: SessionOptions) -> Result<Self> {
        let id = options.nickname.clone().unwrap_or_else(proto::nickname);
        let create = Command::SessionCreate {
            id: &id,
            key: &key,
            options: &options,
        };
        create.line()?;
        let mut control = bridge.open().await?;
        control.send(create).await?;
        let transient = proto::session_reply(&control.read_line().await?)?;
        let key = match key {
            Key::Persistent(private) => private,
            Key::Transient => PrivateKey::from_base64(
                &transient
                    .ok_or_else(|| Error::Protocol("SESSION STATUS without DESTINATION".into()))?,
            )?,
        };
        let (tx, alive) = watch::channel(true);
        let (lookups, requests) = mpsc::unbounded_channel();
        let control = tokio::spawn(serve_control(control, requests, tx));
        Ok(Self {
            bridge,
            id,
            key,
            alive,
            lookups,
            control,
        })
    }

    pub fn id(&self) -> &str {
        &self.id
    }

    pub fn destination(&self) -> &Destination {
        self.key.destination()
    }

    pub fn private_key(&self) -> &PrivateKey {
        &self.key
    }

    pub fn bridge(&self) -> Bridge {
        self.bridge
    }

    pub fn is_alive(&self) -> bool {
        *self.alive.borrow()
    }

    pub async fn closed(&self) {
        let _ = self.alive.clone().wait_for(|alive| !alive).await;
    }

    pub async fn lookup(&self, name: &str) -> Result<Destination> {
        Command::NamingLookup { name }.line()?;
        let (answer, answered) = oneshot::channel();
        self.lookups
            .send((name.to_string(), answer))
            .map_err(|_| closed())?;
        answered.await.map_err(|_| closed())?
    }

    pub async fn resolve(&self, peer: &str) -> Result<Destination> {
        match Destination::from_base64(peer) {
            Ok(dest) => Ok(dest),
            Err(_) => self.lookup(peer).await,
        }
    }

    pub async fn connect(&self, to: &Destination) -> Result<Stream> {
        let mut control = self.bridge.open().await?;
        let connect = Command::StreamConnect { id: &self.id, to };
        control.call(connect, "STREAM", "STATUS").await?;
        Ok(control.into_stream())
    }

    pub async fn accept(&self) -> Result<(Stream, Destination)> {
        let mut control = self.bridge.open().await?;
        let accept = Command::StreamAccept { id: &self.id };
        control.call(accept, "STREAM", "STATUS").await?;
        let peer = proto::accepted_peer(&control.read_line().await?)?;
        Ok((control.into_stream(), peer))
    }
}

impl Drop for StreamSession {
    fn drop(&mut self) {
        self.control.abort();
    }
}

async fn serve_control(
    control: crate::control::Control,
    mut requests: mpsc::UnboundedReceiver<Lookup>,
    alive: watch::Sender<bool>,
) {
    let (mut reader, mut writer) = control.into_split();
    let mut pending: Vec<(String, oneshot::Sender<Result<Destination>>)> = Vec::new();
    loop {
        tokio::select! {
            line = reader.read_line() => {
                let Ok(line) = line else { break };
                if let Some(rest) = line.strip_prefix("PING") {
                    let Ok(pong) = Command::Pong { rest }.line() else { continue };
                    if writer.write_all(pong.as_bytes()).await.is_err() {
                        break;
                    }
                } else if line.starts_with("NAMING REPLY") {
                    let name = crate::Reply::parse(&line)
                        .ok()
                        .and_then(|r| r.get("NAME").map(str::to_string));
                    if let Some(at) = pending.iter().position(|(n, _)| Some(n) == name.as_ref()) {
                        let (_, answer) = pending.swap_remove(at);
                        let _ = answer.send(proto::naming_reply(&line));
                    }
                }
            }
            Some((name, answer)) = requests.recv() => {
                let line = match (Command::NamingLookup { name: &name }).line() {
                    Ok(line) => line,
                    Err(e) => {
                        let _ = answer.send(Err(e));
                        continue;
                    }
                };
                if writer.write_all(line.as_bytes()).await.is_err() {
                    let _ = answer.send(Err(closed()));
                    break;
                }
                pending.push((name, answer));
            }
        }
    }
    for (_, answer) in pending {
        let _ = answer.send(Err(closed()));
    }
    let _ = alive.send(false);
}

fn closed() -> Error {
    Error::Io(std::io::ErrorKind::NotConnected.into())
}
