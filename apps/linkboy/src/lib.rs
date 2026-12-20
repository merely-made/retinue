#![forbid(unsafe_code)]
#![allow(clippy::result_large_err)]

use std::time::{Duration, Instant};

use serial2::SerialPort;

pub mod catalog;
pub mod device;
pub mod discovery;
pub mod download;
pub mod executor;
pub mod flow;
pub mod helper;
pub mod package;
pub mod plan;
pub mod qualify;
pub mod receipt;
pub mod route;
pub mod uf2;
pub mod update;
pub mod verify;

pub use catalog::{
    AuthenticatedPackageIndex, Availability, CatalogError, CatalogPackage, CatalogSignature,
    CatalogSignatureFormat, CatalogState, CatalogTrust, PackageIndex, PackageListing,
    StagedPayload, TrustedCatalogKey, stage_catalog, template_path,
};
pub use device::{
    BoardSelection, BoardSelectionEvidence, BootloaderObservation, DeviceObservation,
    DeviceTransport, HardwareFacts, NativeNodeState,
};
pub use discovery::{
    DiscoveryError, T114LoaderSnapshot, is_first_flash, needs_esp_rom_probe, stock_device,
    t114_loader_snapshot_from_volume, t114_uf2_observation, unique_new_port,
};
pub use download::{DownloadError, Fetch, FetchResponse, FirmwareCache};
pub use executor::{
    DeviceFailure, DeviceRunner, ExecutionError, ExecutionStage, FlashEvent, LiveDeviceRunner,
    ProcessFailure, ProcessRunner, SystemProcessRunner, execute_plan,
};
pub use flow::{FlowError, OwnerFlow, OwnerStage};
pub use helper::verify_installed as verify_helper;
pub use package::{
    BoardFamily, FirmwarePartKind, FlashPackage, FlashRange, FlashRoute, HelperArtifact,
    HelperRequirement, NODE_TIMEBASE_GUARD, NODE_TIMEBASE_PRESERVED_RANGE, PERSISTENT_STATE_SCHEMA,
    PackagePart, PartSource, PersistentStateCompatibility, ProcessorKind, PublisherSignature,
    PublisherSignatureFormat, Qualification, StateImpact, VerifiedPackagePart, helper_platform,
};
pub use package::{BuildFacts, PackageTemplate};
pub use plan::{FlashPlan, PackagePartIdentity, Refusal, RefusalReason, plan_flash};
pub use receipt::{ApplicationVerification, FlashReceipt, ReceiptResult, ReceiptStage};
pub use uf2::{NRF52840_FAMILY_ID, Uf2EncodeError, encode_application};
pub use update::{
    ActivationMode, ReleaseIdentity, UpdateError, UpdateJournal, authenticated_release,
};
pub use verify::{VerificationFailure, verify_application};

pub const PROBE_BAUD: u32 = 115_200;

pub const PROBE_TIMEOUT: Duration = Duration::from_millis(1500);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Board {
    T114,
    HeltecV4,
    Unknown(String),
}

impl Board {
    pub fn from_banner(banner: &str) -> Option<Self> {
        let line = banner.lines().next()?.trim();
        if !line.contains("phy online") && !line.contains("phy ") {
            return None;
        }
        if line.contains("t114") {
            return Some(Board::T114);
        }
        if line.contains("heltec-v4") {
            return Some(Board::HeltecV4);
        }
        Some(Board::Unknown(line.to_string()))
    }

    pub fn flash_route(&self) -> &'static str {
        match self {
            Board::T114 => "stock UF2 volume (serial DFU remains an expert recovery route)",
            Board::HeltecV4 => "ESP ROM loader (espflash)",
            Board::Unknown(_) => "unknown",
        }
    }
}

#[derive(Clone, Debug)]
pub struct Found {
    pub port: String,
    pub board: Option<Board>,
    pub banner: String,
    pub region: Option<String>,
    pub channel: Option<String>,
}

impl Found {
    pub fn describe(&self) -> String {
        match &self.board {
            Some(Board::Unknown(line)) => {
                format!(
                    "{}: a retinue board this build does not know — {line}",
                    self.port
                )
            }
            Some(board) => {
                let mut line = format!("{}: {board:?}", self.port);
                if let Some(region) = &self.region {
                    line.push_str(&format!(" region={region}"));
                }
                if let Some(channel) = &self.channel {
                    line.push_str(&format!(" channel={channel}"));
                }
                line
            }
            None => format!(
                "{}: silent (not a running retinue board, or busy)",
                self.port
            ),
        }
    }
}

pub fn field(banner: &str, key: &str) -> Option<String> {
    let start = banner.find(key)? + key.len();
    let rest = &banner[start..];
    let end = rest
        .find(|c: char| c.is_whitespace() || c == ';')
        .unwrap_or(rest.len());
    Some(rest[..end].to_string())
}

#[allow(clippy::large_enum_variant)]
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("no serial ports found")]
    NoPorts,
    #[error("{0} did not answer as a retinue board")]
    NotOurs(String),
    #[error("{0} is a retinue board this build does not know how to flash")]
    UnknownBoard(String),
    #[error("the bootloader did not appear within {0:?}")]
    NoBootloader(Duration),
    #[error("{tool} is not installed, and {board:?} needs it")]
    MissingTool { tool: &'static str, board: Board },
    #[error("{tool} failed: {message}")]
    ToolFailed { tool: &'static str, message: String },
    #[error("the image {0} does not exist")]
    NoImage(String),
    #[error(transparent)]
    Package(#[from] package::PackageError),
    #[error(transparent)]
    Catalog(#[from] catalog::CatalogError),
    #[error(transparent)]
    Download(#[from] download::DownloadError),
    #[error(transparent)]
    Receipt(#[from] receipt::ReceiptError),
    #[error("{0}")]
    Refused(plan::Refusal),
    #[error(transparent)]
    Execution(#[from] executor::ExecutionError),
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

pub fn ports() -> Result<Vec<String>, Error> {
    let ports = SerialPort::available_ports()?;
    if ports.is_empty() {
        return Err(Error::NoPorts);
    }
    Ok(ports
        .into_iter()
        .map(|path| path.to_string_lossy().into_owned())
        .collect())
}

pub fn identify(port: &str) -> Found {
    let mut answers = converse(port, &["status", "region", "channel"]).unwrap_or_default();
    if Board::from_banner(answers.first().map(String::as_str).unwrap_or_default()).is_none() {
        std::thread::sleep(Duration::from_millis(400));
        answers = converse(port, &["status", "region", "channel"]).unwrap_or_default();
    }
    let banner = answers.first().cloned().unwrap_or_default();
    let board = Board::from_banner(&banner);
    let region = answers
        .get(1)
        .and_then(|answer| field(answer, "region=").or_else(|| terse(answer)));
    let channel = answers
        .get(2)
        .and_then(|answer| field(answer, "channel=").or_else(|| terse(answer)));
    Found {
        port: port.to_string(),
        board,
        banner,
        region,
        channel,
    }
}

fn terse(answer: &str) -> Option<String> {
    let line = answer.lines().find(|line| !line.trim().is_empty())?.trim();
    (line.len() < 60 && !line.contains("phy online")).then(|| line.to_string())
}

pub fn probe(port: &str, line: &str) -> Result<String, Error> {
    Ok(converse(port, &[line])?.pop().unwrap_or_default())
}

pub fn converse(port: &str, lines: &[&str]) -> Result<Vec<String>, Error> {
    let mut serial = SerialPort::open(port, PROBE_BAUD)?;
    serial.set_read_timeout(Duration::from_millis(300))?;
    let _ = serial.set_dtr(true);
    std::thread::sleep(Duration::from_millis(900));

    let result = converse_open(&mut serial, lines);

    let _ = serial.set_dtr(false);
    std::thread::sleep(Duration::from_millis(250));
    result
}

fn converse_open(serial: &mut SerialPort, lines: &[&str]) -> Result<Vec<String>, Error> {
    let mut buffer = [0_u8; 512];
    let mut volunteered = String::new();
    while let Ok(read) = serial.read(&mut buffer) {
        if read == 0 {
            break;
        }
        volunteered.push_str(&String::from_utf8_lossy(&buffer[..read]));
    }

    let mut answers = Vec::with_capacity(lines.len());
    for (index, line) in lines.iter().enumerate() {
        serial.write_all(format!("{line}\n").as_bytes())?;
        serial.flush()?;

        let deadline = Instant::now() + PROBE_TIMEOUT;
        let mut answer = String::new();
        while Instant::now() < deadline {
            match serial.read(&mut buffer) {
                Ok(0) => break,
                Ok(read) => answer.push_str(&String::from_utf8_lossy(&buffer[..read])),
                Err(_) if !answer.is_empty() => break,
                Err(_) => continue,
            }
        }
        if index == 0 {
            answer.insert_str(0, &volunteered);
        }
        answers.push(answer);
    }
    Ok(answers)
}

pub fn enter_bootloader(port: &str, patience: Duration) -> Result<String, Error> {
    let before: std::collections::BTreeSet<String> = ports()?.into_iter().collect();

    let _ = probe(port, "bootloader");

    let _ = touch_1200(port);

    let deadline = Instant::now() + patience;
    let mut original_disappeared = false;
    while Instant::now() < deadline {
        let now: std::collections::BTreeSet<String> = match ports() {
            Ok(ports) => ports.into_iter().collect(),
            Err(_) => {
                std::thread::sleep(Duration::from_millis(100));
                continue;
            }
        };
        if let Some(bootloader_port) =
            bootloader_port_after_transition(&before, &now, port, &mut original_disappeared)
        {
            return Ok(bootloader_port);
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    Err(Error::NoBootloader(patience))
}

fn bootloader_port_after_transition(
    before: &std::collections::BTreeSet<String>,
    now: &std::collections::BTreeSet<String>,
    original_port: &str,
    original_disappeared: &mut bool,
) -> Option<String> {
    if !now.contains(original_port) {
        *original_disappeared = true;
    }

    if *original_disappeared && now.contains(original_port) {
        return Some(original_port.to_string());
    }

    now.difference(before).next().cloned()
}

fn touch_1200(port: &str) -> Result<(), Error> {
    let serial = SerialPort::open(port, 1200)?;
    let _ = serial.set_dtr(false);
    std::thread::sleep(Duration::from_millis(120));
    drop(serial);
    Ok(())
}

pub fn have_tool(tool: &str) -> bool {
    std::process::Command::new(tool)
        .arg("--help")
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok()
}

pub fn run(tool: &'static str, args: &[&str]) -> Result<String, Error> {
    let output = std::process::Command::new(tool)
        .args(args)
        .output()
        .map_err(|error| Error::ToolFailed {
            tool,
            message: error.to_string(),
        })?;
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    if output.status.success() {
        return Ok(stdout);
    }
    let stderr = String::from_utf8_lossy(&output.stderr);
    Err(Error::ToolFailed {
        tool,
        message: format!("{stdout}{stderr}").trim().to_string(),
    })
}

pub fn require_image(image: &str) -> Result<(), Error> {
    if std::path::Path::new(image).exists() {
        Ok(())
    } else {
        Err(Error::NoImage(image.to_string()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const T114: &str = "tulle/t114 phy online; sx1262 online; spi=software; irq=poll; \
                        sync=2b reg=24b4; region=US915 freq=906875000 reset=soft crash=0\r\n";
    const V4: &str = "tulle/heltec-v4 phy online; sx1262 online; sync=2b reg=24b4; \
                      longfast=906875000\r\n";

    #[test]
    fn boards_are_read_from_their_own_banners() {
        assert_eq!(Board::from_banner(T114), Some(Board::T114));
        assert_eq!(Board::from_banner(V4), Some(Board::HeltecV4));
    }

    #[test]
    fn an_unfamiliar_retinue_board_is_named_rather_than_guessed() {
        let banner = "tulle/rak4631 phy online; sx1262 online\r\n";
        match Board::from_banner(banner) {
            Some(Board::Unknown(line)) => assert!(line.contains("rak4631")),
            other => panic!("an unknown board must not be identified as one we know: {other:?}"),
        }
    }

    #[test]
    fn silence_and_strangers_are_not_boards() {
        assert_eq!(Board::from_banner(""), None);
        assert_eq!(Board::from_banner("login: "), None);
        assert_eq!(Board::from_banner("ESP-ROM:esp32s3-20210327"), None);
    }

    #[test]
    fn banner_fields_are_read_for_the_listing() {
        assert_eq!(field(T114, "region=").as_deref(), Some("US915"));
        assert_eq!(field(T114, "freq=").as_deref(), Some("906875000"));
        assert_eq!(field(T114, "reset=").as_deref(), Some("soft"));
        assert_eq!(field(T114, "nothing=").as_deref(), None);
        assert_eq!(field("a; sync=2b; b", "sync=").as_deref(), Some("2b"));
    }

    #[test]
    fn a_found_board_describes_itself_for_a_person() {
        let found = Found {
            port: "COM10".into(),
            board: Some(Board::T114),
            banner: T114.into(),
            region: Some("US915".into()),
            channel: Some("rnode".into()),
        };
        let line = found.describe();
        assert!(line.contains("COM10"), "{line}");
        assert!(line.contains("T114"), "{line}");
        assert!(line.contains("US915"), "{line}");
        assert!(line.contains("rnode"), "{line}");

        let silent = Found {
            port: "COM3".into(),
            board: None,
            banner: String::new(),
            region: None,
            channel: None,
        };
        assert!(silent.describe().contains("silent"));
    }

    #[test]
    fn bootloader_entry_accepts_a_new_port_number() {
        let before = ["COM3".to_string()].into_iter().collect();
        let now = ["COM10".to_string()].into_iter().collect();
        let mut original_disappeared = false;

        assert_eq!(
            bootloader_port_after_transition(&before, &now, "COM3", &mut original_disappeared,)
                .as_deref(),
            Some("COM10")
        );
    }

    #[test]
    fn bootloader_entry_accepts_a_disappeared_and_reused_port_number() {
        let before = ["COM10".to_string()].into_iter().collect();
        let absent = std::collections::BTreeSet::new();
        let returned = ["COM10".to_string()].into_iter().collect();
        let mut original_disappeared = false;

        assert_eq!(
            bootloader_port_after_transition(&before, &absent, "COM10", &mut original_disappeared,),
            None
        );
        assert!(original_disappeared);
        assert_eq!(
            bootloader_port_after_transition(
                &before,
                &returned,
                "COM10",
                &mut original_disappeared,
            )
            .as_deref(),
            Some("COM10")
        );
    }
}
