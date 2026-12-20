use serde::{Deserialize, Serialize};

use super::{
    BoardFamily, FirmwarePartKind, FlashRange, FlashRoute, NODE_TIMEBASE_PRESERVED_RANGE,
    PERSISTENT_STATE_SCHEMA, PayloadFormat, ProcessorKind, StateImpact,
};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HelperArtifact {
    pub platform: String,
    pub binary_sha256: String,
    pub archive_sha256: String,
    pub archive_url: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HelperRequirement {
    pub route: FlashRoute,
    pub program: String,
    pub version: String,
    #[serde(default)]
    pub binary_sha256: Option<String>,
    #[serde(default)]
    pub artifacts: Vec<HelperArtifact>,
    pub license: String,
    pub source_url: String,
    pub notice: String,
}

impl HelperRequirement {
    pub fn artifact_for_current_platform(&self) -> Option<&HelperArtifact> {
        let platform = helper_platform();
        self.artifacts
            .iter()
            .find(|artifact| artifact.platform == platform)
    }

    pub fn expected_binary_sha256(&self) -> Option<&str> {
        self.artifact_for_current_platform()
            .map(|artifact| artifact.binary_sha256.as_str())
            .or(self.binary_sha256.as_deref())
    }
}

pub fn helper_platform() -> String {
    format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH)
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PackagePayload {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    pub format: PayloadFormat,
    pub byte_length: u64,
    pub sha256: String,
    pub write_bytes: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PackagePart {
    pub kind: FirmwarePartKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    pub format: PayloadFormat,
    pub offset: Option<u32>,
    pub byte_length: u64,
    pub sha256: String,
    pub write_bytes: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PublisherSignatureFormat {
    Minisign,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PublisherSignature {
    pub format: PublisherSignatureFormat,
    pub key_id: String,
    pub signed_manifest_url: String,
    pub signed_manifest_sha256: String,
    pub signature: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PackageTarget {
    pub family: BoardFamily,
    pub revision: String,
    pub processor: ProcessorKind,
    pub flash_size: u32,
    pub bootloader: String,
    pub route: FlashRoute,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExpectedApplication {
    pub board: BoardFamily,
    pub version: String,
    #[serde(default)]
    pub manual_check: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RecoveryInstructions {
    pub before_write: String,
    pub after_failure: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PersistentStateCompatibility {
    pub schema: u32,
    pub native_node_guard: bool,
    pub preserved_range: FlashRange,
}

impl PersistentStateCompatibility {
    pub fn supports_native_node_guard(&self) -> bool {
        self.schema == PERSISTENT_STATE_SCHEMA
            && self.native_node_guard
            && self.preserved_range == NODE_TIMEBASE_PRESERVED_RANGE
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FlashPackageManifest {
    pub schema: u32,
    pub package_id: String,
    pub display_name: String,
    pub version: String,
    pub publisher: String,
    pub helpers: Vec<HelperRequirement>,
    #[serde(default)]
    pub payload: Option<PackagePayload>,
    #[serde(default)]
    pub parts: Vec<PackagePart>,
    pub targets: Vec<PackageTarget>,
    #[serde(default)]
    pub write_ranges: Vec<FlashRange>,
    pub preserved_ranges: Vec<FlashRange>,
    pub regions: Vec<String>,
    pub channel_capabilities: Vec<String>,
    pub state_impact: StateImpact,
    pub expected_application: ExpectedApplication,
    pub license: String,
    pub notices: String,
    pub source_revision: String,
    pub source_url: String,
    pub origin_url: String,
    pub publisher_signature: Option<PublisherSignature>,
    pub recovery: RecoveryInstructions,
    #[serde(default)]
    pub persistent_state: Option<PersistentStateCompatibility>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub full_erase: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub qualification: Option<Qualification>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Qualification {
    pub hash_source: String,
    pub hash_recorded_on: String,
    pub structure_checks: String,
    pub companion_checked: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub companion_checked_on: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub companion_receipt: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PartSource<'a> {
    Local(&'a str),
    Download(&'a str),
}

impl PackagePart {
    pub fn source(&self) -> Option<PartSource<'_>> {
        match (&self.path, &self.url) {
            (Some(path), None) => Some(PartSource::Local(path)),
            (None, Some(url)) => Some(PartSource::Download(url)),
            _ => None,
        }
    }

    pub fn label(&self) -> &str {
        match self.source() {
            Some(PartSource::Local(path)) => path,
            Some(PartSource::Download(url)) => url.rsplit('/').next().unwrap_or(url),
            None => "",
        }
    }
}

impl FlashPackageManifest {
    pub fn load(path: impl AsRef<std::path::Path>) -> Result<Self, super::PackageError> {
        let manifest: Self = toml::from_str(&std::fs::read_to_string(path)?)?;
        manifest.validate()?;
        Ok(manifest)
    }

    pub fn validate(&self) -> Result<(), super::PackageError> {
        super::validate::validate_manifest(self)
    }

    pub fn has_downloads(&self) -> bool {
        self.declared_parts()
            .iter()
            .any(|part| matches!(part.source(), Some(PartSource::Download(_))))
    }

    pub fn helper_for(&self, route: &FlashRoute) -> Option<&HelperRequirement> {
        self.helpers.iter().find(|helper| &helper.route == route)
    }

    pub fn write_ranges(&self) -> Vec<FlashRange> {
        if self.parts.is_empty() {
            self.write_ranges.clone()
        } else {
            self.parts
                .iter()
                .filter_map(|part| {
                    Some(FlashRange {
                        start: part.offset?,
                        length: u32::try_from(part.write_bytes).ok()?,
                    })
                })
                .collect()
        }
    }

    pub fn declared_parts(&self) -> Vec<PackagePart> {
        match &self.payload {
            Some(payload) => vec![PackagePart {
                kind: FirmwarePartKind::Application,
                path: payload.path.clone(),
                url: payload.url.clone(),
                format: payload.format.clone(),
                offset: None,
                byte_length: payload.byte_length,
                sha256: payload.sha256.clone(),
                write_bytes: payload.write_bytes,
            }],
            None => self.parts.clone(),
        }
    }
}
