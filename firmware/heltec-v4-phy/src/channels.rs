use embassy_futures::select::{Either, select};
use lora_phy::DelayNs;
use lora_phy::mod_traits::RadioKind;
use radio_hand::announce_reservation::DEFAULT_LEASE;
use radio_hand::channel::rnode::RNodeChannel;
use radio_hand::channel::{Channel as _, ChannelInfo as _, Event};
#[cfg(all(feature = "host-usb", not(feature = "host-uart-low-power")))]
use radio_hand::control::{CONTROL_COMMAND_FRAME_TAG, MAX_CONTROL_COMMAND_FRAME_LEN};
use radio_hand::control::{
    CONTROL_STATUS_FRAME_LEN, CONTROL_STATUS_REQUEST_FRAME_LEN, ControlStatusRequestV1,
    ControlStatusV1,
};
use radio_hand::link::HostLink;
use radio_hand::region::Region;
use radio_hand::settings::{Channel as BootChannel, Settings};

use crate::{power, radio_owner::V4RadioOwner, store, ui};

mod name;

pub fn region_probe(packet: &[u8]) -> Option<Option<Region>> {
    let line = packet
        .strip_suffix(b"\r\n")
        .or_else(|| packet.strip_suffix(b"\n"))?;
    if line == b"region" {
        return Some(None);
    }
    let name = line.strip_prefix(b"region ")?;
    Region::choices()
        .find(|region| region.name().as_bytes().eq_ignore_ascii_case(name))
        .map(Some)
}

pub enum ChannelProbe {
    Report,
    Set(BootChannel),
    #[cfg_attr(feature = "node", allow(dead_code))]
    Unavailable,
}

pub fn channel_probe(packet: &[u8]) -> Option<ChannelProbe> {
    let line = packet
        .strip_suffix(b"\r\n")
        .or_else(|| packet.strip_suffix(b"\n"))?;
    match line {
        b"channel" => Some(ChannelProbe::Report),
        b"channel modem" => Some(ChannelProbe::Set(BootChannel::Modem)),
        b"channel rnode" => Some(ChannelProbe::Set(BootChannel::Rnode)),
        #[cfg(feature = "node")]
        b"channel node" => Some(ChannelProbe::Set(BootChannel::Node)),
        #[cfg(not(feature = "node"))]
        b"channel node" => Some(ChannelProbe::Unavailable),
        _ => None,
    }
}

pub enum Outcome {
    NotAProbe,
    Served,
}

#[cfg(all(feature = "host-usb", not(feature = "host-uart-low-power")))]
const MAX_CONTROL_FRAME_LEN: usize = MAX_CONTROL_COMMAND_FRAME_LEN;
#[cfg(feature = "host-uart-low-power")]
const MAX_CONTROL_FRAME_LEN: usize = CONTROL_STATUS_REQUEST_FRAME_LEN;
const _: () = assert!(MAX_CONTROL_FRAME_LEN >= CONTROL_STATUS_REQUEST_FRAME_LEN);

pub struct ControlFrameStream {
    deframer: selvage::kiss::Deframer<MAX_CONTROL_FRAME_LEN>,
    in_frame: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ControlDemux {
    Ordinary,
    Consumed,
    StatusRequest(ControlStatusRequestV1),
    #[cfg(all(feature = "host-usb", not(feature = "host-uart-low-power")))]
    Command,
}

impl ControlFrameStream {
    pub const fn new() -> Self {
        Self {
            deframer: selvage::kiss::Deframer::new(),
            in_frame: false,
        }
    }

    pub const fn in_frame(&self) -> bool {
        self.in_frame
    }

    #[cfg(all(feature = "host-usb", not(feature = "host-uart-low-power")))]
    pub fn frame(&self) -> &[u8] {
        self.deframer.frame()
    }

    fn classify(&self) -> Option<ControlDemux> {
        let frame = self.deframer.frame();
        if let Ok(request) = ControlStatusRequestV1::decode_frame(frame) {
            return Some(ControlDemux::StatusRequest(request));
        }
        #[cfg(all(feature = "host-usb", not(feature = "host-uart-low-power")))]
        if frame.first() == Some(&CONTROL_COMMAND_FRAME_TAG)
            && radio_hand::control::decode_command_frame(frame).is_ok()
        {
            return Some(ControlDemux::Command);
        }
        None
    }

    pub fn push(&mut self, bytes: &[u8]) -> Option<ControlDemux> {
        let mut completed = None;
        for &byte in bytes {
            if byte == selvage::kiss::FEND {
                self.in_frame = !self.in_frame;
            }
            if self.deframer.push(byte)
                && let Some(demux) = self.classify()
            {
                completed = Some(demux);
            }
        }
        completed
    }

    pub fn demux_byte(&mut self, command_boundary: bool, byte: u8) -> ControlDemux {
        if self.in_frame || (command_boundary && byte == selvage::kiss::FEND) {
            return self.push(&[byte]).unwrap_or(ControlDemux::Consumed);
        }
        ControlDemux::Ordinary
    }
}

pub async fn send_control_status<L: HostLink>(status: ControlStatusV1, host: &mut L) {
    let mut frame = [0_u8; CONTROL_STATUS_FRAME_LEN];
    let mut wire = [0_u8; 2 + CONTROL_STATUS_FRAME_LEN * 2];
    if status.encode_frame(&mut frame).is_ok()
        && let Some(len) = selvage::kiss::encode_into(&frame, &mut wire)
    {
        let _ = host.write_all(&wire[..len]).await;
    }
}

fn timebase_reserve_lease(packet: &[u8]) -> Option<Result<u64, ()>> {
    let line = packet
        .strip_suffix(b"\r\n")
        .or_else(|| packet.strip_suffix(b"\n"))?;
    let argument = line.strip_prefix(b"timebase reserve")?;
    if argument.is_empty() {
        return Some(Ok(DEFAULT_LEASE));
    }
    let digits = argument.strip_prefix(b" ")?;
    if digits.is_empty() {
        return Some(Err(()));
    }
    let mut value = 0_u64;
    for byte in digits {
        if !byte.is_ascii_digit() {
            return Some(Err(()));
        }
        let digit = u64::from(byte - b'0');
        value = match value
            .checked_mul(10)
            .and_then(|value| value.checked_add(digit))
        {
            Some(value) => value,
            None => return Some(Err(())),
        };
    }
    Some(Ok(value))
}

fn timebase_probe(packet: &[u8]) -> Option<TimebaseProbe> {
    let line = packet
        .strip_suffix(b"\r\n")
        .or_else(|| packet.strip_suffix(b"\n"))?;
    if line == b"timebase" {
        return Some(TimebaseProbe::Report);
    }
    timebase_reserve_lease(packet).map(|lease| TimebaseProbe::Reserve(lease))
}

enum TimebaseProbe {
    Report,
    Reserve(Result<u64, ()>),
}

fn decimal(mut value: u64, out: &mut [u8; 20]) -> usize {
    let mut len = 0;
    loop {
        out[len] = b'0' + (value % 10) as u8;
        len += 1;
        value /= 10;
        if value == 0 {
            break;
        }
    }
    out[..len].reverse();
    len
}

pub async fn probe<L: HostLink>(
    packet: &[u8],
    online: &[u8],
    identity_line: &[u8],
    settings: Option<Settings>,
    store: &mut store::SettingsStore,
    host: &mut L,
) -> Outcome {
    if let Some(command) = radio_hand::settings::name::NameCommand::parse(packet) {
        name::serve(command, settings, store, host).await;
        return Outcome::Served;
    }
    if packet == b"status\n" || packet == b"status\r\n" {
        let _ = host.write_all(online).await;
        let _ = host.write_all(identity_line).await;
        let _ = host
            .write_all(
                radio_hand::settings::name::report(settings)
                    .as_str()
                    .as_bytes(),
            )
            .await;
        return Outcome::Served;
    }
    if packet == b"gnss\n" || packet == b"gnss\r\n" {
        use core::fmt::Write as _;
        let mut reply = radio_face::Text::<96>::empty();
        let (accepted, dropped, bytes, errors) = crate::gnss::counters();
        match crate::gnss::latest() {
            radio_face::GnssState::Absent => {
                let _ = write!(
                    &mut reply,
                    "gnss=absent accepted={accepted} dropped={dropped} bytes={bytes} errors={errors}\r\n"
                );
            }
            radio_face::GnssState::NoFix => {
                let _ = write!(
                    &mut reply,
                    "gnss=nofix accepted={accepted} dropped={dropped} bytes={bytes} errors={errors}\r\n"
                );
            }
            radio_face::GnssState::Fix(fix) => {
                let _ = write!(
                    &mut reply,
                    "gnss=fix lat_e7={} lon_e7={} sats={} hdop_tenths={} at={}\r\n",
                    fix.lat_e7, fix.lon_e7, fix.satellites, fix.hdop_tenths, fix.at_uptime_secs
                );
            }
        }
        let _ = host.write_all(reply.as_str().as_bytes()).await;
        return Outcome::Served;
    }
    if let Some(wanted) = timebase_probe(packet) {
        use core::fmt::Write as _;
        let mut reply = radio_face::Text::<96>::empty();
        match wanted {
            TimebaseProbe::Report => match store.announce_reservation_state() {
                Ok(state) => match state.through() {
                    Some(through) => {
                        let mut digits = [0_u8; 20];
                        let len = decimal(through, &mut digits);
                        let _ = write!(
                            &mut reply,
                            "timebase through={}\r\n",
                            core::str::from_utf8(&digits[..len]).unwrap_or("?")
                        );
                    }
                    None => {
                        let _ = write!(&mut reply, "timebase uncommissioned\r\n");
                    }
                },
                Err(_) => {
                    let _ = write!(&mut reply, "timebase unavailable: reservation corrupt\r\n");
                }
            },
            TimebaseProbe::Reserve(Err(())) => {
                let _ = write!(&mut reply, "timebase reserve invalid lease\r\n");
            }
            TimebaseProbe::Reserve(Ok(lease)) => match store.reserve_announce_lease(lease) {
                Ok(active) => {
                    let mut floor = [0_u8; 20];
                    let mut through = [0_u8; 20];
                    let floor_len = decimal(active.floor(), &mut floor);
                    let through_len = decimal(active.reserved_through(), &mut through);
                    let _ = write!(
                        &mut reply,
                        "timebase reserved floor={} through={}; rebooting\r\n",
                        core::str::from_utf8(&floor[..floor_len]).unwrap_or("?"),
                        core::str::from_utf8(&through[..through_len]).unwrap_or("?"),
                    );
                    let _ = host.write_all(reply.as_str().as_bytes()).await;
                    embassy_time::Timer::after_millis(250).await;
                    esp_hal::system::software_reset();
                }
                Err(_) => {
                    let _ = write!(&mut reply, "timebase reserve failed\r\n");
                }
            },
        }
        let _ = host.write_all(reply.as_str().as_bytes()).await;
        return Outcome::Served;
    }
    if packet == b"ui\n" || packet == b"ui\r\n" {
        use core::fmt::Write as _;
        let diagnostic = ui::diagnostic();
        let mut reply = radio_face::Text::<80>::empty();
        let _ = write!(
            &mut reply,
            "ui={}; display={}; screen={}; button={}; host={}\r\n",
            diagnostic.state,
            diagnostic.display,
            diagnostic.screen,
            diagnostic.button,
            diagnostic.host,
        );
        let _ = host.write_all(reply.as_str().as_bytes()).await;
        return Outcome::Served;
    }
    if let Some(wanted) = region_probe(packet) {
        use core::fmt::Write as _;
        let mut reboot = false;
        let mut reply = radio_face::Text::<64>::empty();
        match (settings, wanted) {
            (None, _) => {
                let _ = write!(&mut reply, "region unavailable: no identity\r\n");
            }
            (Some(current), None) => {
                let _ = write!(&mut reply, "region={}\r\n", current.region.name());
            }
            (Some(current), Some(region)) => {
                let next = Settings { region, ..current };
                match store.save(&next) {
                    Ok(_) => {
                        reboot = true;
                        let _ = write!(&mut reply, "region={}; rebooting\r\n", region.name());
                    }
                    Err(_) => {
                        let _ = write!(&mut reply, "region write failed\r\n");
                    }
                }
            }
        }
        let _ = host.write_all(reply.as_str().as_bytes()).await;
        if reboot {
            embassy_time::Timer::after_millis(250).await;
            esp_hal::system::software_reset();
        }
        return Outcome::Served;
    }
    if let Some(wanted) = channel_probe(packet) {
        let mut reboot = false;
        let reply = match (settings, wanted) {
            (None, _) => &b"channel unavailable: no identity\r\n"[..],
            (_, ChannelProbe::Unavailable) => &b"channel node unavailable on this board\r\n"[..],
            (Some(current), ChannelProbe::Report) => match current.channel {
                BootChannel::Modem => &b"channel=modem\r\n"[..],
                BootChannel::LegacyNode | BootChannel::Node if cfg!(feature = "node") => {
                    &b"channel=node\r\n"[..]
                }
                BootChannel::LegacyNode | BootChannel::Node => {
                    &b"channel=node unavailable on this board\r\n"[..]
                }
                BootChannel::Rnode => &b"channel=rnode\r\n"[..],
            },
            (Some(current), ChannelProbe::Set(channel)) => {
                let next = Settings { channel, ..current };
                match store.save(&next) {
                    Ok(_) => {
                        reboot = true;
                        &b"channel set; rebooting\r\n"[..]
                    }
                    Err(_) => &b"channel write failed\r\n"[..],
                }
            }
        };
        let _ = host.write_all(reply).await;
        if reboot {
            embassy_time::Timer::after_millis(250).await;
            esp_hal::system::software_reset();
        }
        return Outcome::Served;
    }
    Outcome::NotAProbe
}

pub async fn serve_rnode<RK, DLY, L>(
    mut owner: V4RadioOwner<RK, DLY>,
    online: &[u8],
    identity_line: &[u8],
    mut host: L,
) -> !
where
    RK: RadioKind,
    DLY: DelayNs,
    L: HostLink,
{
    let mut channel = RNodeChannel::new();

    loop {
        {
            let _awake = power::Awake::new();
            match owner.ensure_rx().await {
                Ok(true) => owner.radio_online(),
                Ok(false) => {}
                Err(crate::radio_owner::RxSetupFault::Prepare) => {
                    owner.radio_fault(5, "RX SETUP");
                    embassy_time::Timer::after_millis(250).await;
                    continue;
                }
                Err(crate::radio_owner::RxSetupFault::Arm) => {
                    owner.radio_fault(5, "RX ARM");
                    embassy_time::Timer::after_millis(250).await;
                    continue;
                }
            }
        }

        let mut host_packet = [0_u8; 64];
        let mut radio_frame = [0_u8; selvage::MAX_RADIO_FRAME_LEN];
        let outcome = select(host.read(&mut host_packet), owner.wait_rx_irq());
        let outcome = if channel.at_boundary() {
            outcome.await
        } else {
            let _awake = power::Awake::new();
            outcome.await
        };
        let _awake = power::Awake::new();
        match outcome {
            Either::Second(Ok(())) => {
                let Some(frame) = (match owner.collect(&mut radio_frame).await {
                    Ok(frame) => frame,
                    Err(_) => {
                        owner.radio_fault(6, "RADIO RX");
                        continue;
                    }
                }) else {
                    continue;
                };
                owner.note_radio_frame(&frame);
                let mut exec = owner.executive();
                let _ = channel
                    .serve(
                        &mut exec,
                        &mut host,
                        Event::RadioFrame {
                            frame: &radio_frame[..frame.len],
                            rssi: frame.rssi,
                            snr: frame.snr,
                        },
                    )
                    .await;
            }
            Either::Second(Err(_)) => {
                owner.radio_fault(6, "RADIO RX");
            }
            Either::First(Err(_)) | Either::First(Ok(0)) => {}
            Either::First(Ok(length)) => {
                owner.note_host_activity();
                let packet = &host_packet[..length];
                if channel.at_boundary()
                    && matches!(
                        owner.probe(packet, online, identity_line, &mut host).await,
                        Outcome::Served
                    )
                {
                    continue;
                }
                let mut exec = owner.executive();
                let _ = channel
                    .serve(&mut exec, &mut host, Event::HostBytes(packet))
                    .await;
            }
        }
    }
}

#[cfg(test)]
mod tests;
