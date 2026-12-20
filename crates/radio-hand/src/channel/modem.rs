use selvage::{CommandStream, MAX_COMMAND_LEN};

use crate::channel::{Channel, ChannelInfo, Event};
use crate::dispatch;
use crate::executive::{ChipDiagnostics, Executive};
use crate::link::{Flow, HostLink};

pub struct ModemChannel<D> {
    diagnostics: D,
    stream: CommandStream,
    command: [u8; MAX_COMMAND_LEN],
}

impl<D> ModemChannel<D> {
    pub fn new(diagnostics: D) -> Self {
        Self {
            diagnostics,
            stream: CommandStream::new(),
            command: [0_u8; MAX_COMMAND_LEN],
        }
    }
}

impl<D> ChannelInfo for ModemChannel<D> {
    fn at_boundary(&self) -> bool {
        self.stream.is_boundary()
    }
}

impl<L, RK, DLY, D> Channel<L, RK, DLY> for ModemChannel<D>
where
    L: HostLink,
    RK: lora_phy::mod_traits::RadioKind,
    DLY: lora_phy::DelayNs,
    D: ChipDiagnostics<RK, DLY>,
{
    async fn start(&mut self, exec: &mut Executive<'_, RK, DLY>, link: &mut L) -> Flow {
        let _ = (exec, link);
        self.stream = CommandStream::new();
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
                dispatch::on_host_bytes(
                    link,
                    exec,
                    &mut self.stream,
                    &mut self.command,
                    &self.diagnostics,
                    bytes,
                )
                .await
                .flow
            }
            Event::RadioFrame { frame, rssi, snr } => {
                dispatch::on_radio_frame(link, exec, frame, rssi, snr).await
            }
            Event::Beat | Event::Wake => Flow::Continue,
        }
    }
}
