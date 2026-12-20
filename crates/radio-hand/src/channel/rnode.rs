use core::fmt::Write as _;

use crate::channel::{Channel, ChannelInfo, Event};
use crate::executive::Executive;
use crate::link::{Flow, HostLink};
use crate::rnode::{self, Command, cmd};

const OUT_BUF: usize = rnode::encoded_max(rnode::MAX_AIR_FRAME);

struct State {
    pending: rnode::Pending,
    radio_on: bool,
    over_air_mtu: u16,
    refused: u16,
    unhandled: u16,
    unhandled_marker: u8,
    dropped: u16,
}

pub struct RNodeChannel {
    deframer: rnode::Deframer,
    state: State,
    out: [u8; OUT_BUF],
}

impl Default for RNodeChannel {
    fn default() -> Self {
        Self::new()
    }
}

impl RNodeChannel {
    pub const fn new() -> Self {
        Self {
            deframer: rnode::Deframer::new(),
            state: State {
                pending: rnode::Pending::new(),
                radio_on: false,
                over_air_mtu: 0,
                refused: 0,
                unhandled: 0,
                unhandled_marker: 0,
                dropped: 0,
            },
            out: [0; OUT_BUF],
        }
    }

    async fn on_line<L: HostLink>(&mut self, line: &[u8], link: &mut L) -> Flow {
        let line = line
            .strip_suffix(b"\r\n")
            .or_else(|| line.strip_suffix(b"\n"))
            .unwrap_or(line);
        if line != b"rnode" {
            return Flow::Continue;
        }
        let mut out = radio_face::Text::<128>::empty();
        let _ = write!(
            &mut out,
            "rnode radio={} overmtu={} refused={} unhandled={} last=0x{:02x} dropped={} \
             airmtu={}\r\n",
            if self.state.radio_on { "on" } else { "off" },
            self.state.over_air_mtu,
            self.state.refused,
            self.state.unhandled,
            self.state.unhandled_marker,
            self.state.dropped,
            rnode::MAX_AIR_FRAME,
        );
        Flow::from(link.write_all(out.as_str().as_bytes()).await)
    }
}

impl ChannelInfo for RNodeChannel {
    fn at_boundary(&self) -> bool {
        self.deframer.is_idle()
    }

    fn banner(&self) -> bool {
        false
    }
}

async fn reply<L: HostLink>(link: &mut L, out: &mut [u8], command: u8, payload: &[u8]) -> Flow {
    match rnode::encode(command, payload, out) {
        Some(len) => Flow::from(link.write_all(&out[..len]).await),
        None => Flow::Continue,
    }
}

async fn handle<L, RK, DLY>(
    frame: &[u8],
    state: &mut State,
    out: &mut [u8],
    exec: &mut Executive<'_, RK, DLY>,
    link: &mut L,
) -> Flow
where
    L: HostLink,
    RK: lora_phy::mod_traits::RadioKind,
    DLY: lora_phy::DelayNs,
{
    let Some(command) = rnode::decode(frame) else {
        return Flow::Continue;
    };

    state.pending.accept(&command);
    if let Some((marker, payload)) = rnode::answer(&command) {
        return reply(link, out, marker, &payload).await;
    }

    match command {
        Command::RadioState(true) => {
            let applied = match state.pending.profile() {
                Some(profile) => exec.apply_profile(&profile).await == selvage::CONFIG_ACCEPTED,
                None => false,
            };
            state.radio_on = applied;
            if applied {
                exec.request_rx();
            }
            reply(link, out, cmd::RADIO_STATE, &[u8::from(applied)]).await
        }
        Command::RadioState(false) => {
            state.radio_on = false;
            reply(link, out, cmd::RADIO_STATE, &[0]).await
        }

        Command::Data(packet) => {
            if !state.radio_on {
                state.refused = state.refused.saturating_add(1);
                return Flow::Continue;
            }
            if packet.len() > rnode::MAX_AIR_FRAME {
                state.over_air_mtu = state.over_air_mtu.saturating_add(1);
                return Flow::Continue;
            }
            let code = exec.transmit(packet).await;
            if code == selvage::TX_ACCEPTED {
                return Flow::Continue;
            }
            state.refused = state.refused.saturating_add(1);
            match rnode::tx_error(code) {
                Some(error) => reply(link, out, cmd::ERROR, &[error]).await,
                None => Flow::Continue,
            }
        }

        Command::Unhandled(marker) => {
            state.unhandled = state.unhandled.saturating_add(1);
            state.unhandled_marker = marker;
            Flow::Continue
        }

        Command::Detect(_)
        | Command::FirmwareVersion
        | Command::Platform
        | Command::Mcu
        | Command::Frequency(_)
        | Command::Bandwidth(_)
        | Command::TxPower(_)
        | Command::SpreadingFactor(_)
        | Command::CodingRate(_)
        | Command::AirtimeLock { .. }
        | Command::Leave
        | Command::Ready => Flow::Continue,
    }
}

impl<L, RK, DLY> Channel<L, RK, DLY> for RNodeChannel
where
    L: HostLink,
    RK: lora_phy::mod_traits::RadioKind,
    DLY: lora_phy::DelayNs,
{
    async fn start(&mut self, exec: &mut Executive<'_, RK, DLY>, link: &mut L) -> Flow {
        let _ = (exec, link);
        self.deframer.reset();
        self.state.pending = rnode::Pending::new();
        self.state.radio_on = false;
        Flow::Continue
    }

    async fn serve(
        &mut self,
        exec: &mut Executive<'_, RK, DLY>,
        link: &mut L,
        event: Event<'_>,
    ) -> Flow {
        match event {
            Event::HostBytes(bytes) => {
                let framed = if self.deframer.is_idle() {
                    let start = bytes.iter().position(|&byte| byte == selvage::kiss::FEND);
                    let text = &bytes[..start.unwrap_or(bytes.len())];
                    if !text.is_empty() && self.on_line(text, link).await == Flow::Detach {
                        return Flow::Detach;
                    }
                    &bytes[start.unwrap_or(bytes.len())..]
                } else {
                    bytes
                };

                for &byte in framed {
                    if self.deframer.push(byte)
                        && handle(
                            self.deframer.frame(),
                            &mut self.state,
                            &mut self.out,
                            exec,
                            link,
                        )
                        .await
                            == Flow::Detach
                    {
                        return Flow::Detach;
                    }
                }
                Flow::Continue
            }

            Event::RadioFrame { frame, rssi, snr } => {
                if !self.state.radio_on {
                    self.state.dropped = self.state.dropped.saturating_add(1);
                    return Flow::Continue;
                }
                let stats = [
                    (cmd::STAT_RSSI, rnode::rssi_wire(rssi)),
                    (cmd::STAT_SNR, rnode::snr_wire(snr)),
                ];
                for (marker, value) in stats {
                    if reply(link, &mut self.out, marker, &[value]).await == Flow::Detach {
                        return Flow::Detach;
                    }
                }
                reply(link, &mut self.out, cmd::DATA, frame).await
            }

            Event::Beat | Event::Wake => Flow::Continue,
        }
    }
}
