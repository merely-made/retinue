extern crate alloc;

use alloc::vec::Vec;

use retinue::destination::DestinationName;
use retinue::hash::{ADDRESS_HASH_LEN, AddressHash, NameHash};
use retinue::identity::PrivateIdentity;
use retinue::node::{Action, Actions, Node};

pub const REPLAY_SEED: [u8; 64] = [0x11; 64];

pub fn replay_name_hash() -> NameHash {
    DestinationName::new("retinue", ["node"]).name_hash()
}

pub fn replay_node<const PEERS: usize, const ACTIONS: usize, const LINKS: usize>()
-> Node<PEERS, ACTIONS, LINKS> {
    Node::new(
        PrivateIdentity::from_secret_bytes(&REPLAY_SEED),
        replay_name_hash(),
    )
}

pub const VERSION: u8 = 1;

pub const ACTION_SEND: u8 = 0x01;
pub const ACTION_LEARNED: u8 = 0x02;
pub const ACTION_LINK_UP: u8 = 0x03;
pub const ACTION_LINK_DOWN: u8 = 0x04;
pub const ACTION_DATA: u8 = 0x05;
pub const ACTION_RESOURCE: u8 = 0x06;
pub const ACTION_LINK_REQUEST_TIMED_OUT: u8 = 0x07;
pub const ACTION_RESOURCE_WITH_METADATA: u8 = 0x08;

pub fn encode_actions<const N: usize>(actions: &Actions<N>) -> Vec<u8> {
    let mut out = Vec::new();
    out.push(VERSION);
    out.push(actions.len() as u8);
    out.extend_from_slice(&actions.overflowed().to_le_bytes());

    for action in actions.iter() {
        match action {
            Action::Send { interface, packet } => {
                out.push(ACTION_SEND);
                out.extend_from_slice(&interface.to_le_bytes());
                let bytes = packet.encode();
                out.extend_from_slice(&(bytes.len() as u16).to_le_bytes());
                out.extend_from_slice(&bytes);
            }
            Action::Learned { destination } => {
                out.push(ACTION_LEARNED);
                push_hash(&mut out, destination);
            }
            Action::LinkUp { link_id } => {
                out.push(ACTION_LINK_UP);
                push_hash(&mut out, link_id);
            }
            Action::LinkDown { link_id } => {
                out.push(ACTION_LINK_DOWN);
                push_hash(&mut out, link_id);
            }
            Action::LinkRequestTimedOut { link_id } => {
                out.push(ACTION_LINK_REQUEST_TIMED_OUT);
                push_hash(&mut out, link_id);
            }
            Action::Data { link_id, payload } => {
                out.push(ACTION_DATA);
                push_hash(&mut out, link_id);
                out.extend_from_slice(&(payload.len() as u16).to_le_bytes());
                out.extend_from_slice(payload);
            }
            Action::Resource {
                link_id,
                data,
                metadata,
            } => {
                out.push(match metadata {
                    Some(_) => ACTION_RESOURCE_WITH_METADATA,
                    None => ACTION_RESOURCE,
                });
                push_hash(&mut out, link_id);
                out.extend_from_slice(&(data.len() as u16).to_le_bytes());
                out.extend_from_slice(data);
                if let Some(metadata) = metadata {
                    out.extend_from_slice(&(metadata.len() as u16).to_le_bytes());
                    out.extend_from_slice(metadata);
                }
            }
        }
    }
    out
}

pub fn encode_nothing() -> Vec<u8> {
    alloc::vec![VERSION, 0, 0, 0]
}

fn push_hash(out: &mut Vec<u8>, hash: &AddressHash) {
    debug_assert_eq!(hash.as_slice().len(), ADDRESS_HASH_LEN);
    out.extend_from_slice(hash.as_slice());
}

pub fn to_hex(bytes: &[u8], out: &mut [u8]) -> usize {
    let mut at = 0;
    for byte in bytes {
        if at + 2 > out.len() {
            break;
        }
        out[at] = hex_digit(byte >> 4);
        out[at + 1] = hex_digit(byte & 0x0f);
        at += 2;
    }
    at
}

pub fn from_hex(text: &[u8], out: &mut [u8]) -> Option<usize> {
    if !text.len().is_multiple_of(2) {
        return None;
    }
    let mut at = 0;
    for pair in text.chunks(2) {
        if at >= out.len() {
            return None;
        }
        out[at] = (nibble(pair[0])? << 4) | nibble(pair[1])?;
        at += 1;
    }
    Some(at)
}

fn hex_digit(nibble: u8) -> u8 {
    match nibble {
        0..=9 => b'0' + nibble,
        _ => b'a' + (nibble - 10),
    }
}

fn nibble(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_round_trips() {
        let bytes = [0x00, 0x1f, 0xa5, 0xff, 0x10];
        let mut text = [0_u8; 10];
        let written = to_hex(&bytes, &mut text);
        assert_eq!(&text[..written], b"001fa5ff10");

        let mut back = [0_u8; 5];
        assert_eq!(from_hex(&text[..written], &mut back), Some(5));
        assert_eq!(back, bytes);
    }

    #[test]
    fn odd_length_hex_is_refused() {
        let mut out = [0_u8; 4];
        assert_eq!(from_hex(b"abc", &mut out), None);
    }

    #[test]
    fn a_non_hex_digit_is_refused() {
        let mut out = [0_u8; 4];
        assert_eq!(from_hex(b"ab!f", &mut out), None);
    }

    #[test]
    fn a_timed_out_request_has_its_own_tag() {
        use retinue::announce::AnnounceBlob;
        let mut node = replay_node::<32, 8, 4>();
        let peer = Node::<32, 8, 4>::new(
            PrivateIdentity::from_secret_bytes(&[0x22; 64]),
            DestinationName::new("retinue", ["peer"]).name_hash(),
        );
        let blob = AnnounceBlob::from_wire([2; retinue::announce::RAND_HASH_LEN]);
        node.ingest(0, &peer.announce(&blob, None), 0);
        let opened = node
            .open_link(peer.destination(), 0, &[0x31; 64], 0)
            .unwrap();
        let Some(Action::Send { packet, .. }) = opened.iter().next() else {
            panic!("a request");
        };
        let id = retinue::link::link_id(packet).unwrap();

        let deadline = retinue::node::link_request_timeout(0);
        let encoded = encode_actions(&node.poll(deadline, 0, None));
        let mut expected = alloc::vec![VERSION, 1, 0, 0, ACTION_LINK_REQUEST_TIMED_OUT];
        expected.extend_from_slice(id.as_slice());
        assert_eq!(encoded, expected);
    }

    #[test]
    fn the_replay_identity_is_fixed() {
        let mut text = [0_u8; 32];
        let written = to_hex(
            replay_node::<32, 8, 4>().destination().as_slice(),
            &mut text,
        );
        assert_eq!(
            core::str::from_utf8(&text[..written]).unwrap(),
            "185efd55eca87398a50cdc3a78979a8b"
        );
    }
}
