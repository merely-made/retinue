use alloc::vec::Vec;

use heapless::Vec as BoundedVec;

#[cfg(doc)]
use super::link_request_timeout;
use crate::hash::AddressHash;
use crate::packet::Packet;

pub type InterfaceId = u32;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    Send {
        interface: InterfaceId,
        packet: Packet,
    },
    Learned { destination: AddressHash },
    LinkUp { link_id: AddressHash },
    LinkDown { link_id: AddressHash },
    LinkRequestTimedOut { link_id: AddressHash },
    Data {
        link_id: AddressHash,
        payload: Vec<u8>,
    },
    Resource {
        link_id: AddressHash,
        data: Vec<u8>,
        metadata: Option<Vec<u8>>,
    },
}

#[derive(Debug)]
pub struct Actions<const N: usize> {
    items: BoundedVec<Action, N>,
    overflowed: u16,
}

impl<const N: usize> Actions<N> {
    pub(super) fn new() -> Self {
        Self {
            items: BoundedVec::new(),
            overflowed: 0,
        }
    }

    pub(super) fn push(&mut self, action: Action) -> bool {
        if self.items.push(action).is_err() {
            self.overflowed = self.overflowed.saturating_add(1);
            false
        } else {
            true
        }
    }

    pub fn iter(&self) -> impl Iterator<Item = &Action> {
        self.items.iter()
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    pub fn overflowed(&self) -> u16 {
        self.overflowed
    }
}

impl<const N: usize> IntoIterator for Actions<N> {
    type Item = Action;
    type IntoIter = <BoundedVec<Action, N> as IntoIterator>::IntoIter;

    fn into_iter(self) -> Self::IntoIter {
        self.items.into_iter()
    }
}
