mod carriers;
#[cfg(any(feature = "serial", feature = "tulle-radio"))]
mod radio;
mod settings;
mod syntax;
#[cfg(test)]
mod tests;

use alloc::string::{String, ToString};
use alloc::vec::Vec;
use core::fmt;

use std::time::Duration;

use crate::ifac::ConfigError;

use super::local::{SharedInstance, SharedInstanceKind};

pub use carriers::{Carrier, IdBeacon, RnsAttached, UdpCarrier};
#[cfg(feature = "i2p")]
pub use carriers::{I2pAttached, I2pCarrier};
pub use settings::InterfaceSettings;

#[derive(Clone, Debug)]
pub struct RnsConfig {
    pub shared_instance: SharedInstance,
    pub interfaces: Vec<Result<RnsInterface, RnsConfigError>>,
}

#[derive(Clone, Debug)]
pub struct RnsInterface {
    pub name: String,
    pub enabled: bool,
    pub settings: InterfaceSettings,
    pub carrier: Carrier,
}

#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum RnsConfigError {
    Syntax { line: usize },
    Value {
        interface: String,
        key: String,
        value: String,
    },
    Missing { interface: String, key: String },
    UnsupportedType { interface: String, kind: String },
    Ifac {
        interface: String,
        error: ConfigError,
    },
}

impl fmt::Display for RnsConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Syntax { line } => write!(f, "config syntax error on line {line}"),
            Self::Value {
                interface,
                key,
                value,
            } => write!(f, "{interface}: invalid {key} = {value}"),
            Self::Missing { interface, key } => write!(f, "{interface}: {key} is required"),
            Self::UnsupportedType { interface, kind } => {
                write!(f, "{interface}: interface type {kind} is not supported")
            }
            Self::Ifac { interface, error } => write!(f, "{interface}: IFAC: {error}"),
        }
    }
}

impl std::error::Error for RnsConfigError {}

impl RnsConfig {
    pub fn parse(text: &str) -> Result<Self, RnsConfigError> {
        let doc = syntax::parse(text)?;
        let reticulum = Keys {
            name: "reticulum",
            section: &doc.reticulum,
        };
        let mut shared_instance = SharedInstance::default();
        if let Some(name) = reticulum.str("instance_name") {
            shared_instance.instance_name = name.to_string();
        }
        if let Some(port) = reticulum.int("shared_instance_port")? {
            shared_instance.port = port;
        }
        match reticulum.str("shared_instance_type").map(str::to_lowercase) {
            Some(kind) if kind == "tcp" => shared_instance.kind = SharedInstanceKind::Tcp,
            Some(kind) if kind == "unix" => shared_instance.kind = SharedInstanceKind::Unix,
            _ => {}
        }
        let interfaces = doc
            .interfaces
            .iter()
            .map(|section| {
                RnsInterface::from_keys(&Keys {
                    name: &section.name,
                    section,
                })
            })
            .collect();
        Ok(Self {
            shared_instance,
            interfaces,
        })
    }
}

impl RnsInterface {
    fn from_keys(keys: &Keys<'_>) -> Result<Self, RnsConfigError> {
        let kind = keys.str("type").ok_or_else(|| keys.missing("type"))?;
        let enabled = keys.bool("interface_enabled")?.unwrap_or(false)
            || keys.bool("enabled")?.unwrap_or(false);
        let (carrier, ifac_default) = carriers::carrier(kind, keys)?;
        let settings = InterfaceSettings::from_keys(keys, ifac_default)?;
        let carrier = carrier.with_settings(&settings);
        Ok(Self {
            name: keys.name.to_string(),
            enabled,
            settings,
            carrier,
        })
    }
}

pub(super) struct Keys<'a> {
    name: &'a str,
    section: &'a syntax::Section,
}

impl<'a> Keys<'a> {
    fn str(&self, key: &str) -> Option<&'a str> {
        self.section
            .keys
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.as_str())
    }

    fn bad(&self, key: &str, value: &str) -> RnsConfigError {
        RnsConfigError::Value {
            interface: self.name.to_string(),
            key: key.to_string(),
            value: value.to_string(),
        }
    }

    fn missing(&self, key: &str) -> RnsConfigError {
        RnsConfigError::Missing {
            interface: self.name.to_string(),
            key: key.to_string(),
        }
    }

    fn parsed<T>(
        &self,
        key: &str,
        parse: impl FnOnce(&str) -> Option<T>,
    ) -> Result<Option<T>, RnsConfigError> {
        self.str(key)
            .map(|v| parse(v).ok_or_else(|| self.bad(key, v)))
            .transpose()
    }

    fn bool(&self, key: &str) -> Result<Option<bool>, RnsConfigError> {
        self.parsed(key, syntax::boolean)
    }

    fn int<T: TryFrom<i64>>(&self, key: &str) -> Result<Option<T>, RnsConfigError> {
        self.parsed(key, |v| v.trim().parse::<i64>().ok()?.try_into().ok())
    }

    fn ranged<T: TryFrom<i64>>(
        &self,
        key: &str,
        keep: impl Fn(i64) -> bool,
    ) -> Result<Option<T>, RnsConfigError> {
        let value = self.int::<i64>(key)?;
        Ok(value.filter(|&v| keep(v)).and_then(|v| v.try_into().ok()))
    }

    fn float(&self, key: &str) -> Result<Option<f64>, RnsConfigError> {
        self.parsed(key, |v| {
            v.trim().parse::<f64>().ok().filter(|x| x.is_finite())
        })
    }

    fn duration(&self, key: &str, unit: f64) -> Result<Option<Duration>, RnsConfigError> {
        self.parsed(key, |v| {
            let secs = v.trim().parse::<f64>().ok()? * unit;
            Duration::try_from_secs_f64(secs).ok()
        })
    }

    fn hz(&self, key: &str) -> Result<Option<u64>, RnsConfigError> {
        self.parsed(key, |v| {
            let hz = v.trim().parse::<f64>().ok()?;
            (hz.is_finite() && hz >= 0.0).then(|| hz.round() as u64)
        })
    }
}
