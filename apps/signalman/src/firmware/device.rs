use std::path::Path;

use linkboy::{DeviceObservation, FlashEvent, FlowError};

use super::FirmwareError;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeviceCandidate {
    pub port: String,
    pub board: Option<String>,
    pub banner: String,
    pub region: Option<String>,
    pub channel: Option<String>,
    pub known: bool,
}

impl DeviceCandidate {
    pub fn summary(&self) -> String {
        match (&self.board, self.known) {
            (Some(board), true) => {
                let mut line = format!("{} — {board}", self.port);
                if let Some(region) = &self.region {
                    line.push_str(&format!(", region {region}"));
                }
                if let Some(channel) = &self.channel {
                    line.push_str(&format!(", channel {channel}"));
                }
                line
            }
            (Some(board), false) => {
                format!("{} — {board} (this build cannot flash it)", self.port)
            }
            (None, _) => format!("{} — silent (not running, or in use)", self.port),
        }
    }
}

pub fn survey_devices() -> Vec<DeviceCandidate> {
    let Ok(ports) = linkboy::ports() else {
        return Vec::new();
    };
    survey_ports(ports)
}

pub fn survey_ports(ports: impl IntoIterator<Item = String>) -> Vec<DeviceCandidate> {
    ports
        .into_iter()
        .map(|port| {
            let found = linkboy::identify(&port);
            let known = matches!(
                found.board,
                Some(linkboy::Board::HeltecV4 | linkboy::Board::T114)
            );
            DeviceCandidate {
                port: found.port,
                board: found.board.map(|board| match board {
                    linkboy::Board::Unknown(line) => line,
                    other => format!("{other:?}"),
                }),
                banner: found.banner,
                region: found.region,
                channel: found.channel,
                known,
            }
        })
        .collect()
}

pub fn observe_device(
    port: &str,
    selection: Option<(linkboy::BoardFamily, String)>,
) -> Result<DeviceObservation, FirmwareError> {
    observe_device_with_t114_loader_snapshot(port, selection, None)
}

pub fn observe_device_with_t114_loader_snapshot(
    port: &str,
    selection: Option<(linkboy::BoardFamily, String)>,
    loader_snapshot: Option<&linkboy::T114LoaderSnapshot>,
) -> Result<DeviceObservation, FirmwareError> {
    observe_device_with_board_selection_and_t114_loader_snapshot(
        port,
        selection
            .map(|(family, revision)| linkboy::BoardSelection::owner_confirmed(family, revision)),
        loader_snapshot,
    )
}

pub fn observe_device_with_board_selection_and_t114_loader_snapshot(
    port: &str,
    selection: Option<linkboy::BoardSelection>,
    loader_snapshot: Option<&linkboy::T114LoaderSnapshot>,
) -> Result<DeviceObservation, FirmwareError> {
    let found = linkboy::identify(port);
    let mut observation = DeviceObservation::from_found(&found);
    if let Some(selection) = selection.clone() {
        observation = observation.confirm_board_selection(selection);
    }
    if let Some(snapshot) = loader_snapshot {
        if !matches!(
            selection.as_ref().map(|selection| &selection.family),
            Some(linkboy::BoardFamily::T114)
        ) {
            return Err(FirmwareError::LoaderSnapshot(
                "a T114 loader record requires an explicit t114@revision selection".into(),
            ));
        }
        let facts = snapshot.serial_dfu_observation();
        observation = observation.with_hardware(linkboy::HardwareFacts {
            processor: facts.processor.clone(),
            flash_size: facts.flash_size,
            bootloader: facts.bootloader.clone(),
            loader_route: Some("captured-t114-loader-snapshot".into()),
            bootloader_usb: Some(facts),
        });
    }
    if linkboy::needs_esp_rom_probe(&observation) {
        let mut process = linkboy::SystemProcessRunner::default();
        let facts = linkboy::route::esp_rom::discover(&mut process, port)
            .map_err(|error| FirmwareError::Execution(linkboy::ExecutionError::Process(error)))?;
        observation = observation.with_hardware(linkboy::HardwareFacts {
            processor: facts.processor.clone(),
            flash_size: facts.flash_size,
            bootloader: facts.bootloader.clone(),
            loader_route: Some("esp-rom".into()),
            bootloader_usb: Some(facts),
        });
    }
    Ok(observation)
}

pub fn observe_t114_serial_dfu_port(
    port: &str,
    revision: String,
    loader_snapshot: &linkboy::T114LoaderSnapshot,
) -> DeviceObservation {
    let facts = loader_snapshot.serial_dfu_observation();
    DeviceObservation::from_bootloader(
        linkboy::DeviceTransport::SerialDfuPort(port.to_string()),
        facts.clone(),
    )
    .confirm_board(linkboy::BoardFamily::T114, revision)
    .with_hardware(linkboy::HardwareFacts {
        processor: facts.processor.clone(),
        flash_size: facts.flash_size,
        bootloader: facts.bootloader.clone(),
        loader_route: Some("captured-t114-loader-snapshot".into()),
        bootloader_usb: Some(facts),
    })
}

pub fn observe_t114_uf2_volume(
    volume: &str,
    revision: String,
) -> Result<(DeviceObservation, linkboy::T114LoaderSnapshot), FirmwareError> {
    let (observation, snapshot) =
        linkboy::t114_uf2_observation(volume).map_err(FirmwareError::Discovery)?;
    Ok((
        observation.confirm_board(linkboy::BoardFamily::T114, revision),
        snapshot,
    ))
}

pub fn capture_t114_uf2_volume(
    volume: &str,
    revision: String,
    record_path: impl AsRef<Path>,
) -> Result<DeviceObservation, FirmwareError> {
    let (observation, snapshot) = observe_t114_uf2_volume(volume, revision)?;
    snapshot
        .save_json(record_path)
        .map_err(|error| FirmwareError::LoaderSnapshot(error.to_string()))?;
    Ok(observation)
}

pub fn refusal_lines(error: &FlowError) -> Vec<String> {
    match error {
        FlowError::Refused(refusal) => refusal.reasons.iter().map(ToString::to_string).collect(),
        other => vec![other.to_string()],
    }
}

pub fn describe_event(event: &FlashEvent) -> Option<String> {
    Some(match event {
        FlashEvent::Inspecting { device, package_id } => {
            format!("Inspecting {device} for {package_id}")
        }
        FlashEvent::WaitingForOwnerAction { message } => message.clone(),
        FlashEvent::EnteringBootloader => "Putting the board in its bootloader".into(),
        FlashEvent::Rediscovering => "Waiting for the board to come back".into(),
        FlashEvent::Erasing => "Erasing".into(),
        FlashEvent::Writing { written, total } => {
            let pct = if *total > 0 {
                (*written as f64 / *total as f64 * 100.0).round() as u32
            } else {
                0
            };
            format!("Writing {written} of {total} bytes ({pct}%)")
        }
        FlashEvent::VerifyingTransfer => "Verifying what was written".into(),
        FlashEvent::Rebooting => "Rebooting the board".into(),
        FlashEvent::VerifyingApplication => "Asking the board what it is now".into(),
        FlashEvent::Complete { .. }
        | FlashEvent::ManualCheckRequired { .. }
        | FlashEvent::RecoveryRequired { .. } => return None,
        FlashEvent::Refused { reasons } => {
            format!(
                "Refused: {}",
                reasons
                    .iter()
                    .map(ToString::to_string)
                    .collect::<Vec<_>>()
                    .join("; ")
            )
        }
    })
}

pub fn event_progress(event: &FlashEvent) -> Option<f32> {
    match event {
        FlashEvent::Writing { written, total } if *total > 0 => {
            Some((*written as f32 / *total as f32).clamp(0.0, 1.0))
        }
        _ => None,
    }
}
