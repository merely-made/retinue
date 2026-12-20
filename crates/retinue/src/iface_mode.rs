#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum InterfaceMode {
    #[default]
    Full,
    PointToPoint,
    AccessPoint,
    Roaming,
    Boundary,
    Gateway,
    Internal,
}

impl InterfaceMode {
    pub const ALL: [Self; 7] = [
        Self::Full,
        Self::PointToPoint,
        Self::AccessPoint,
        Self::Roaming,
        Self::Boundary,
        Self::Gateway,
        Self::Internal,
    ];
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ModeFlags {
    pub from_internal: bool,
    pub to_internal: bool,
}

impl Default for ModeFlags {
    fn default() -> Self {
        Self {
            from_internal: true,
            to_internal: false,
        }
    }
}

pub const fn announce_permitted(
    out: InterfaceMode,
    from: Option<InterfaceMode>,
    local: bool,
    flags: ModeFlags,
) -> bool {
    use InterfaceMode::{AccessPoint, Boundary, Internal, Roaming};
    if local {
        return !matches!(out, AccessPoint);
    }
    let Some(from) = from else {
        return false;
    };
    if !flags.from_internal && matches!(from, Internal) {
        return false;
    }
    match out {
        AccessPoint => false,
        Internal => flags.to_internal || !matches!(from, Boundary),
        Roaming => !matches!(from, Roaming | Boundary),
        Boundary => !matches!(from, Roaming),
        _ => true,
    }
}

pub const fn discovers_paths(mode: InterfaceMode) -> Option<&'static [InterfaceMode]> {
    use InterfaceMode::{AccessPoint, Boundary, Gateway, Internal, Roaming};
    match mode {
        AccessPoint | Gateway | Roaming | Internal => Some(&InterfaceMode::ALL),
        Boundary => Some(&[Boundary, Gateway]),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::InterfaceMode::*;
    use super::*;

    const FLAGS: ModeFlags = ModeFlags {
        from_internal: true,
        to_internal: false,
    };

    fn relay(out: InterfaceMode, from: InterfaceMode) -> bool {
        announce_permitted(out, Some(from), false, FLAGS)
    }

    #[test]
    fn own_announces_skip_only_access_points() {
        for out in InterfaceMode::ALL {
            assert_eq!(
                announce_permitted(out, None, true, FLAGS),
                out != AccessPoint
            );
        }
    }

    #[test]
    fn relays_follow_the_mode_matrix() {
        for from in InterfaceMode::ALL {
            assert!(!relay(AccessPoint, from));
            assert_eq!(relay(Roaming, from), !matches!(from, Roaming | Boundary));
            assert_eq!(relay(Boundary, from), from != Roaming);
            assert_eq!(relay(Internal, from), from != Boundary);
            for out in [Full, PointToPoint, Gateway] {
                assert!(relay(out, from));
            }
        }
        assert!(!announce_permitted(Full, None, false, FLAGS), "no next hop");
    }

    #[test]
    fn internal_flags_open_and_close_their_paths() {
        let to_internal = ModeFlags {
            to_internal: true,
            ..FLAGS
        };
        assert!(announce_permitted(
            Internal,
            Some(Boundary),
            false,
            to_internal
        ));
        let closed = ModeFlags {
            from_internal: false,
            ..FLAGS
        };
        assert!(!announce_permitted(Full, Some(Internal), false, closed));
        assert!(announce_permitted(Full, Some(Gateway), false, closed));
        assert!(
            announce_permitted(Full, Some(Internal), true, closed),
            "own announces"
        );
    }

    #[test]
    fn discovery_modes() {
        assert_eq!(discovers_paths(Full), None);
        assert_eq!(discovers_paths(PointToPoint), None);
        assert_eq!(discovers_paths(Gateway), Some(&InterfaceMode::ALL[..]));
        assert_eq!(discovers_paths(Boundary), Some(&[Boundary, Gateway][..]));
    }
}
