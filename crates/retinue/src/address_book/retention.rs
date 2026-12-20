use super::AddressBook;
use crate::hash::AddressHash;

pub const DESTINATION_TIMEOUT_SECS: u64 = 7 * 24 * 60 * 60;
pub const UNUSED_DESTINATION_LINGER_SECS: u64 = 6 * 60;
pub const RATCHET_EXPIRY_SECS: u64 = 30 * 24 * 60 * 60;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Retention {
    pub unused_linger: u64,
    pub unused_timeout: u64,
    pub ratchet_expiry: u64,
}

impl Retention {
    pub const fn rns(ticks_per_second: u64) -> Self {
        Self {
            unused_linger: UNUSED_DESTINATION_LINGER_SECS.saturating_mul(ticks_per_second),
            unused_timeout: (DESTINATION_TIMEOUT_SECS * 5 / 4).saturating_mul(ticks_per_second),
            ratchet_expiry: RATCHET_EXPIRY_SECS.saturating_mul(ticks_per_second),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CleanReceipt {
    pub removed: usize,
    pub ratchets_expired: usize,
}

impl AddressBook {
    pub fn clean(
        &mut self,
        now: u64,
        retention: &Retention,
        in_use: impl Fn(AddressHash) -> bool,
    ) -> CleanReceipt {
        let before = self.peers.len();
        self.peers.retain(|destination, peer| {
            let idle = if peer.last_used == 0 {
                now.saturating_sub(peer.last_heard) > retention.unused_linger
            } else {
                now.saturating_sub(peer.last_used) > retention.unused_timeout
            };
            peer.retained || !idle || in_use(*destination)
        });
        let mut ratchets_expired = 0;
        for peer in self.peers.values_mut() {
            if peer.ratchet.is_some()
                && now.saturating_sub(peer.ratchet_received) > retention.ratchet_expiry
            {
                peer.ratchet = None;
                ratchets_expired += 1;
            }
        }
        CleanReceipt {
            removed: before - self.peers.len(),
            ratchets_expired,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::announce_at;
    use super::*;

    const POLICY: Retention = Retention {
        unused_linger: 10,
        unused_timeout: 100,
        ratchet_expiry: 1_000,
    };

    #[test]
    fn unused_peers_are_cleaned_by_usage_unless_retained_or_in_use() {
        let mut book = AddressBook::new();
        let [never, used, retained, routed] =
            [1, 2, 3, 4].map(|byte| announce_at(&mut book, byte, None, 0));
        book.mark_used(used, 5);
        book.set_retained(retained, true, 5);

        let receipt = book.clean(11, &POLICY, |d| d == routed);
        assert_eq!(receipt.removed, 1);
        assert!(!book.knows(never));
        assert!(book.knows(used) && book.knows(retained) && book.knows(routed));

        assert_eq!(book.clean(106, &POLICY, |d| d == routed).removed, 1);
        assert!(!book.knows(used) && book.knows(retained));
        book.set_retained(retained, false, 200);
        assert_eq!(book.clean(300, &POLICY, |d| d == routed).removed, 0);
        assert_eq!(book.clean(301, &POLICY, |d| d == routed).removed, 1);
        assert!(book.knows(routed));
    }

    #[test]
    fn a_received_ratchet_expires_from_when_it_was_first_heard() {
        let mut book = AddressBook::new();
        let dest = announce_at(&mut book, 7, Some([1; 32]), 0);
        book.set_retained(dest, true, 0);
        announce_at(&mut book, 7, Some([1; 32]), 600);
        announce_at(&mut book, 7, None, 700);
        assert_eq!(book.resolve(dest).unwrap().ratchet, Some([1; 32]));
        assert_eq!(book.clean(1_001, &POLICY, |_| false).ratchets_expired, 1);
        assert_eq!(book.resolve(dest).unwrap().ratchet, None);

        announce_at(&mut book, 7, Some([2; 32]), 1_500);
        assert_eq!(book.clean(2_500, &POLICY, |_| false).ratchets_expired, 0);
        assert_eq!(book.resolve(dest).unwrap().ratchet_received, 1_500);
    }

    #[test]
    fn rns_periods_scale_by_tick_rate() {
        let millis = Retention::rns(1_000);
        assert_eq!(millis.unused_linger, 360_000);
        assert_eq!(millis.unused_timeout, 756_000_000);
        assert_eq!(millis.ratchet_expiry, 2_592_000_000);
    }
}
