use alloc::vec::Vec;

use super::{Channel, Envelope, SEQ_MODULUS};

impl<const WINDOW: usize, const QUEUE: usize, const REORDER: usize>
    Channel<WINDOW, QUEUE, REORDER>
{
    #[must_use]
    pub fn handle(&mut self, envelope: Envelope) -> bool {
        let ahead = envelope.sequence.wrapping_sub(self.recv_next);
        if ahead == 0 {
            if self.inbox.is_full() {
                return false;
            }
            let _ = self.inbox.push_back((envelope.msgtype, envelope.payload));
            self.recv_next = self.recv_next.wrapping_add(1);
            self.pump();
            true
        } else if (ahead as u32) < SEQ_MODULUS / 2 {
            if self.reorder.is_full() && !self.reorder.contains_key(&envelope.sequence) {
                return false;
            }
            let _ = self
                .reorder
                .entry(envelope.sequence)
                .or_insert((envelope.msgtype, envelope.payload));
            true
        } else {
            true
        }
    }

    fn pump(&mut self) {
        while !self.inbox.is_full() {
            let Some(next) = self.reorder.remove(&self.recv_next) else {
                break;
            };
            let _ = self.inbox.push_back(next);
            self.recv_next = self.recv_next.wrapping_add(1);
        }
    }

    pub fn recv(&mut self) -> Option<Vec<u8>> {
        self.recv_message().map(|(_, payload)| payload)
    }

    pub fn recv_message(&mut self) -> Option<(u16, Vec<u8>)> {
        self.pump();
        self.inbox.pop_front()
    }
}
