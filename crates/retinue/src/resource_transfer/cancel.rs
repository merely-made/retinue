use crate::link::{CTX_RESOURCE_RCL, Link};
use crate::packet::Packet;
use crate::resource::Advertisement;
use crate::token::IV_LEN;

pub(super) fn cancel_packet(
    link: &Link,
    context: u8,
    resource_hash: &[u8],
    iv: &[u8; IV_LEN],
) -> Packet {
    link.sealed_packet(context, resource_hash, iv)
}

pub(super) fn names_resource(link: &Link, packet: &Packet, resource_hash: &[u8; 32]) -> bool {
    link.decrypt(packet)
        .is_ok_and(|plain| plain.get(..32) == Some(resource_hash.as_slice()))
}

pub fn reject(link: &Link, advertisement: &Packet, iv: &[u8; IV_LEN]) -> Option<Packet> {
    let plain = link.decrypt(advertisement).ok()?;
    let adv = Advertisement::parse(&plain).ok()?;
    (adv.resource_hash.len() == 32)
        .then(|| cancel_packet(link, CTX_RESOURCE_RCL, &adv.resource_hash, iv))
}
