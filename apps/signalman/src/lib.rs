#![forbid(unsafe_code)]

use std::time::Duration;

use postilion::{Event, Peer, Sent};

#[cfg(feature = "comms")]
pub mod comms_adapter;
pub mod firmware;
pub mod management;
pub mod message;
#[cfg(feature = "comms")]
pub mod message_view;
pub mod observation;
#[cfg(feature = "comms")]
pub mod radio_comms;
pub mod survey;
pub use signalman_messages::voice;

pub use firmware::{
    DeviceCandidate, FirmwareCatalog, FirmwareDownloadWorker, FirmwareError, FirmwareInstallNotice,
    FirmwareInstallRecovery, FirmwareInstallStage, FirmwareInstallUpdate, FirmwareInstallWorker,
    FirmwareInstaller, FirmwareOffer, FirmwareReview, FirmwareStanding, FirmwareVendor,
    FirmwareView, InstallerWake, RadioFirmware, capture_t114_uf2_volume, describe_event,
    event_progress, observe_device, observe_device_with_board_selection_and_t114_loader_snapshot,
    observe_device_with_t114_loader_snapshot, observe_t114_serial_dfu_port,
    observe_t114_uf2_volume, refusal_lines, survey_devices, survey_ports,
};

pub const SEND_PATIENCE: Duration = Duration::from_secs(75);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Command<'a> {
    Blank,
    Peers,
    To(&'a str),
    Say(&'a str),
    Quit,
    Announce,
    Who,
    Unknown(&'a str),
}

pub fn parse(line: &str) -> Command<'_> {
    let line = line.trim();
    if line.is_empty() {
        return Command::Blank;
    }
    if let Some(rest) = line.strip_prefix('/') {
        let (word, argument) = match rest.split_once(char::is_whitespace) {
            Some((word, argument)) => (word, argument.trim()),
            None => (rest, ""),
        };
        return match word {
            "peers" => Command::Peers,
            "to" => Command::To(argument),
            "quit" | "exit" => Command::Quit,
            "announce" => Command::Announce,
            "who" | "me" => Command::Who,
            other => Command::Unknown(other),
        };
    }
    Command::Say(line)
}

pub fn describe(peer: &Peer) -> String {
    let name = peer.name.as_deref().unwrap_or("(unnamed)");
    match peer.stamp_cost {
        Some(cost) => format!("  {} {name} stamp={cost}", peer.destination),
        None => format!("  {} {name}", peer.destination),
    }
}

pub fn render(event: &Event) -> Option<String> {
    Some(match event {
        Event::PeerAppeared(peer) => {
            let name = peer.name.as_deref().unwrap_or("(unnamed)");
            format!("[peer] {} {name} appeared", peer.destination)
        }
        Event::Message { from, payload, .. } => {
            let title = String::from_utf8_lossy(&payload.title);
            let body = String::from_utf8_lossy(&payload.content);
            format!("[{from}] {title}: {body}")
        }
        Event::Dropped(reason) => format!("[dropped] {reason}"),
    })
}

pub fn report(sent: &Sent, prefix: &str) -> String {
    match sent {
        Sent::HandedToRadio { mode, .. } => format!("(handed to radio via {mode:?})"),
        Sent::NoSuchPeer => format!("(nobody matching {prefix} announced in time)"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commands_are_told_from_messages_by_their_slash() {
        assert_eq!(parse(""), Command::Blank);
        assert_eq!(parse("   "), Command::Blank);
        assert_eq!(parse("/peers"), Command::Peers);
        assert_eq!(parse("/to abc123"), Command::To("abc123"));
        assert_eq!(parse("/to   abc123  "), Command::To("abc123"));
        assert_eq!(parse("/quit"), Command::Quit);
        assert_eq!(parse("/exit"), Command::Quit);
        assert_eq!(parse("/announce"), Command::Announce);
        assert_eq!(parse("/who"), Command::Who);
        assert_eq!(parse("/frobnicate"), Command::Unknown("frobnicate"));
        assert_eq!(parse("hello there"), Command::Say("hello there"));
    }

    #[test]
    fn only_a_leading_slash_commands() {
        assert_eq!(parse("and/or"), Command::Say("and/or"));
        assert_eq!(parse("  hi /peers"), Command::Say("hi /peers"));
    }

    #[test]
    fn a_bare_to_is_an_empty_prefix_rather_than_a_parse_failure() {
        assert_eq!(parse("/to"), Command::To(""));
    }
}
