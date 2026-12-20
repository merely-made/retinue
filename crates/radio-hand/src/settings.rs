use core::fmt;

pub mod name;
pub use name::DeviceName;

pub const IDENTITY_LEN: usize = 64;

pub const ENCODED_LEN: usize = (IDENTITY_LEN + 4 + 1 + name::MAX_NAME_LEN + 3) & !3;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[repr(u8)]
pub enum Channel {
    #[default]
    Modem = 0,
    LegacyNode = 1,
    Rnode = 2,
    Node = 3,
}

impl Channel {
    pub fn from_byte(byte: u8) -> Option<Self> {
        match byte {
            0 => Some(Channel::Modem),
            1 => Some(Channel::LegacyNode),
            2 => Some(Channel::Rnode),
            3 => Some(Channel::Node),
            _ => None,
        }
    }

    pub fn as_byte(self) -> u8 {
        self as u8
    }

    pub const fn requests_native_node(self) -> bool {
        matches!(self, Self::LegacyNode | Self::Node)
    }

    pub const fn native_node_guarded(self) -> bool {
        matches!(self, Self::Node)
    }

    const fn persisted_byte(self) -> u8 {
        match self {
            Self::LegacyNode => Self::Node as u8,
            other => other as u8,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Settings {
    pub identity: [u8; IDENTITY_LEN],
    pub channel: Channel,
    pub region: crate::region::Region,
    pub device_name: DeviceName,
}
impl fmt::Debug for Settings {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Settings")
            .field("identity", &"[redacted]")
            .field("channel", &self.channel)
            .field("region", &self.region)
            .field("device_name", &self.device_name)
            .finish()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingsError {
    Truncated,
}

impl Settings {
    pub fn new(identity: [u8; IDENTITY_LEN]) -> Self {
        Self {
            identity,
            channel: Channel::default(),
            region: crate::region::Region::default(),
            device_name: DeviceName::default(),
        }
    }

    pub fn decode(body: &[u8]) -> Result<Self, SettingsError> {
        if body.len() < IDENTITY_LEN {
            return Err(SettingsError::Truncated);
        }
        let mut identity = [0_u8; IDENTITY_LEN];
        identity.copy_from_slice(&body[..IDENTITY_LEN]);

        let channel = body
            .get(IDENTITY_LEN)
            .copied()
            .and_then(Channel::from_byte)
            .unwrap_or_default();

        let region = body
            .get(IDENTITY_LEN + 1)
            .copied()
            .and_then(crate::region::Region::from_byte)
            .unwrap_or_default();

        let device_name = body
            .get(68)
            .and_then(|&len| {
                body.get(69..69 + usize::from(len))
                    .and_then(DeviceName::parse)
            })
            .unwrap_or_default();

        Ok(Self {
            identity,
            channel,
            region,
            device_name,
        })
    }

    pub fn encode(&self, out: &mut [u8; ENCODED_LEN]) -> usize {
        out[..IDENTITY_LEN].copy_from_slice(&self.identity);
        out[IDENTITY_LEN] = self.channel.persisted_byte();
        out[IDENTITY_LEN + 1] = self.region.as_byte();
        out[IDENTITY_LEN + 2..].fill(0);
        let name = self.device_name.as_str().as_bytes();
        out[68] = name.len() as u8;
        out[69..69 + name.len()].copy_from_slice(name);
        ENCODED_LEN
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::fmt::Write;
    use heapless::String;

    fn identity() -> [u8; IDENTITY_LEN] {
        let mut id = [0_u8; IDENTITY_LEN];
        for (i, byte) in id.iter_mut().enumerate() {
            *byte = i as u8;
        }
        id
    }

    #[test]
    fn round_trips() {
        let settings = Settings {
            identity: identity(),
            channel: Channel::Node,
            region: crate::region::Region::Us915,
            device_name: DeviceName::parse(b"SB1").unwrap(),
        };
        let mut body = [0_u8; ENCODED_LEN];
        let len = settings.encode(&mut body);
        assert_eq!(Settings::decode(&body[..len]).unwrap(), settings);
    }

    #[test]
    fn a_legacy_identity_only_body_keeps_its_identity() {
        let legacy = identity();
        let read = Settings::decode(&legacy).expect("the original record must still read");
        assert_eq!(read.identity, legacy, "the identity survives verbatim");
        assert_eq!(read.channel, Channel::Modem, "and defaults to the modem");
        assert_eq!(
            read.region,
            crate::region::Region::Unset,
            "and to no region: an old record never inherits someone's rules"
        );
    }

    #[test]
    fn an_unknown_channel_falls_back_without_losing_the_identity() {
        let mut body = [0_u8; ENCODED_LEN];
        body[..IDENTITY_LEN].copy_from_slice(&identity());
        body[IDENTITY_LEN] = 0xEE;

        let read = Settings::decode(&body).expect("an odd preference is not a bad record");
        assert_eq!(read.identity, identity(), "the identity is what matters");
        assert_eq!(read.channel, Channel::Modem, "and the board still boots");
        assert_eq!(read.region, crate::region::Region::Unset);
    }

    #[test]
    fn a_longer_body_from_a_later_firmware_is_read_as_far_as_it_is_understood() {
        let mut body = [0_u8; ENCODED_LEN + 32];
        body[..IDENTITY_LEN].copy_from_slice(&identity());
        body[IDENTITY_LEN] = Channel::Node.as_byte();
        body[ENCODED_LEN..].fill(0xAB);

        let read = Settings::decode(&body).unwrap();
        assert_eq!(read.identity, identity());
        assert_eq!(read.channel, Channel::Node);
    }

    #[test]
    fn legacy_node_byte_is_read_but_every_rewrite_arms_the_guard() {
        let mut legacy = [0_u8; ENCODED_LEN];
        legacy[..IDENTITY_LEN].copy_from_slice(&identity());
        legacy[IDENTITY_LEN] = 1;

        let read = Settings::decode(&legacy).expect("legacy node settings remain readable");
        assert_eq!(read.identity, identity());
        assert_eq!(read.channel, Channel::LegacyNode);
        assert!(read.channel.requests_native_node());
        assert!(!read.channel.native_node_guarded());

        let mut rewritten = [0_u8; ENCODED_LEN];
        read.encode(&mut rewritten);
        assert_eq!(rewritten[IDENTITY_LEN], Channel::Node.as_byte());
        assert_eq!(Settings::decode(&rewritten).unwrap().channel, Channel::Node);
    }

    #[test]
    fn a_body_shorter_than_an_identity_is_refused() {
        assert_eq!(
            Settings::decode(&[0_u8; IDENTITY_LEN - 1]),
            Err(SettingsError::Truncated)
        );
    }

    #[test]
    fn names_extend_old_settings_without_changing_identity_or_preferences() {
        assert_eq!(
            ENCODED_LEN % 4,
            0,
            "board flash reads require word alignment"
        );
        let mut settings = Settings::new(identity());
        settings.channel = Channel::Rnode;
        settings.region = crate::region::Region::Us915;
        settings.device_name = DeviceName::parse(b"SB1").unwrap();
        let mut body = [0; ENCODED_LEN];
        settings.encode(&mut body);
        assert_eq!(&body[..64], &identity());
        assert_eq!(&body[66..68], &[0, 0]);
        for len in [64, 68, 69, 70, 71] {
            let old = Settings::decode(&body[..len]).unwrap();
            assert_eq!(old.identity, settings.identity);
            assert_eq!(old.device_name, DeviceName::default());
        }
        let old = Settings::decode(&body[..68]).unwrap();
        assert_eq!(
            (old.channel, old.region),
            (settings.channel, settings.region)
        );
        assert_eq!(Settings::decode(&body).unwrap(), settings);
        body[69] = b'\n';
        assert_eq!(
            Settings::decode(&body).unwrap().device_name,
            DeviceName::default()
        );
        body[68] = 255;
        assert_eq!(Settings::decode(&body).unwrap().identity, settings.identity);
    }

    #[test]
    fn every_known_channel_round_trips() {
        for channel in [Channel::Modem, Channel::Node, Channel::Rnode] {
            let settings = Settings {
                identity: identity(),
                channel,
                region: crate::region::Region::Unset,
                device_name: DeviceName::default(),
            };
            let mut body = [0_u8; ENCODED_LEN];
            let len = settings.encode(&mut body);
            assert_eq!(Settings::decode(&body[..len]).unwrap().channel, channel);
            assert_eq!(Channel::from_byte(channel.as_byte()), Some(channel));
        }
    }

    #[test]
    fn old_firmware_unknown_channel_rule_will_recover_from_guarded_node() {
        assert_eq!(Channel::Node.as_byte(), 3);
        assert_ne!(Channel::Node.as_byte(), 1);
        assert!(Channel::Node.native_node_guarded());
    }

    #[test]
    fn debug_redacts_private_identity_but_keeps_boot_metadata() {
        let mut identity = [0; IDENTITY_LEN];
        identity[..20].copy_from_slice(b"identity-secret-mark");
        let settings = Settings {
            identity,
            channel: Channel::Node,
            region: crate::region::Region::Us915,
            device_name: DeviceName::default(),
        };
        let mut rendered = String::<256>::new();
        write!(&mut rendered, "{settings:?}").unwrap();
        assert!(!rendered.contains("identity-secret-mark"));
        assert!(rendered.contains("Node"));
        assert!(rendered.contains("Us915"));
    }
}
