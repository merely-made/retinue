use retinue::destination::DestinationName;
use retinue::hash::AddressHash;
use retinue::identity::Identity;

pub fn delivery_name() -> DestinationName {
    DestinationName::new("lxmf", ["delivery"])
}

pub fn delivery_destination(identity: &Identity) -> AddressHash {
    delivery_name().destination_hash(identity)
}
