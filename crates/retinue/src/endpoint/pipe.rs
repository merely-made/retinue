use alloc::vec::Vec;

use std::ffi::OsString;
use std::io;
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use tokio::process::{Child, Command};

use crate::ifac::Ifac;
use crate::node::InterfaceMode;

use super::interface::InterfaceId;
use super::mtu::HwMtu;
use super::pump::{Framing, PumpEnd, carry};
use super::runtime::{Endpoint, endpoint_closed, track};

pub const PIPE_HW_MTU: usize = 1064;
const PIPE_BITRATE_GUESS: u64 = 1_000_000;
const MIN_RESPAWN_DELAY: Duration = Duration::from_millis(100);

#[derive(Clone, Debug)]
pub struct PipeConfig {
    pub argv: Vec<OsString>,
    pub respawn_delay: Duration,
    pub ifac: Option<Ifac>,
}

impl PipeConfig {
    pub fn new(argv: Vec<OsString>) -> Self {
        Self {
            argv,
            respawn_delay: Duration::from_secs(5),
            ifac: None,
        }
    }

    fn spawn(&self) -> io::Result<Child> {
        let (program, args) = self
            .argv
            .split_first()
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "empty pipe command"))?;
        Command::new(program)
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
    }
}

impl Endpoint {
    pub async fn attach_pipe(&self, config: PipeConfig) -> io::Result<InterfaceId> {
        if !self.shared.is_running() {
            return Err(endpoint_closed());
        }
        let mut child = Some(config.spawn()?);
        let attached = self.shared.add_interface(
            PIPE_HW_MTU,
            config.ifac.clone(),
            InterfaceMode::Full,
            true,
            HwMtu::Protocol,
        );
        if !attached.registered {
            return Err(endpoint_closed());
        }
        let (id, online, mut out) = (attached.id, attached.online, attached.outbound);
        self.set_interface_bitrate(id, Some(PIPE_BITRATE_GUESS));
        let shared = Arc::clone(&self.shared);
        let started = track(&self.shared, async move {
            loop {
                if let Some(mut running) = child.take() {
                    let (Some(stdout), Some(stdin)) = (running.stdout.take(), running.stdin.take())
                    else {
                        unreachable!("both pipes were requested");
                    };
                    let end = carry(&shared, id, &online, &mut out, Framing::Hdlc, stdout, stdin);
                    let end = end.await;
                    let _ = running.kill().await;
                    if end == PumpEnd::Closed {
                        return;
                    }
                }
                tokio::time::sleep(config.respawn_delay.max(MIN_RESPAWN_DELAY)).await;
                if shared.with_iface(id, |_| ()).is_none() {
                    return;
                }
                child = config.spawn().ok();
            }
        });
        if !started {
            self.shared.forget_interface(id);
            return Err(endpoint_closed());
        }
        Ok(id)
    }
}
