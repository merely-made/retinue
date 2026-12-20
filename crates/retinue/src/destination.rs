#[allow(unused_imports)]
use alloc::vec::Vec;

use alloc::string::String;

use crate::hash::{AddressHash, NameHash};
use crate::identity::Identity;

#[derive(Clone, PartialEq, Eq, Hash)]
pub struct DestinationName {
    expanded: String,
    name_hash: NameHash,
}

impl DestinationName {
    pub fn new<I, S>(app_name: &str, aspects: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        Self::try_new(app_name, aspects).expect("dots can't be used in app names or aspects")
    }

    pub fn try_new<I, S>(app_name: &str, aspects: I) -> Option<Self>
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        if app_name.contains('.') {
            return None;
        }
        let mut expanded = String::from(app_name);
        for aspect in aspects {
            let aspect = aspect.as_ref();
            if aspect.contains('.') {
                return None;
            }
            expanded.push('.');
            expanded.push_str(aspect);
        }
        let name_hash = NameHash::of(expanded.as_bytes());
        Some(Self {
            expanded,
            name_hash,
        })
    }

    pub fn expanded(&self) -> &str {
        &self.expanded
    }

    pub fn name_hash(&self) -> NameHash {
        self.name_hash
    }

    pub fn destination_hash(&self, identity: &Identity) -> AddressHash {
        destination_hash(self.name_hash, identity.hash())
    }
}

impl core::fmt::Debug for DestinationName {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "DestinationName({})", self.expanded)
    }
}

pub fn destination_hash(name_hash: NameHash, identity_hash: AddressHash) -> AddressHash {
    let mut buf = [0u8; crate::hash::NAME_HASH_LEN + crate::hash::ADDRESS_HASH_LEN];
    buf[..crate::hash::NAME_HASH_LEN].copy_from_slice(name_hash.as_slice());
    buf[crate::hash::NAME_HASH_LEN..].copy_from_slice(identity_hash.as_slice());
    AddressHash::of(&buf)
}

impl DestinationName {
    pub fn plain_hash(&self) -> AddressHash {
        AddressHash::of(self.name_hash.as_slice())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn aspects_join_with_dots() {
        let n = DestinationName::new("example_utilities", ["announcesample", "fruits"]);
        assert_eq!(n.expanded(), "example_utilities.announcesample.fruits");
    }

    #[test]
    fn dots_are_refused_in_app_names_and_aspects() {
        assert!(DestinationName::try_new("a.b", ["c"]).is_none());
        assert!(DestinationName::try_new("a", ["b.c"]).is_none());
        assert_eq!(
            DestinationName::try_new("a", ["b", "c"])
                .unwrap()
                .expanded(),
            "a.b.c"
        );
    }

    #[test]
    #[should_panic(expected = "dots")]
    fn new_panics_on_a_dotted_aspect() {
        let _ = DestinationName::new("a", ["b.c"]);
    }

    #[test]
    fn no_aspects_is_just_the_app_name() {
        let n = DestinationName::new("retinue", Vec::<&str>::new());
        assert_eq!(n.expanded(), "retinue");
    }
}
