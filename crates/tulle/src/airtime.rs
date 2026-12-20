use std::collections::VecDeque;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AnnouncePacing {
    Unlimited,
    Limited { cap_per_mille: u16 },
}

impl AnnouncePacing {
    pub const RNS_DEFAULT: Self = Self::Limited { cap_per_mille: 20 };

    pub const fn cooldown_after_send_ms(self, airtime_ms: u64) -> Option<u64> {
        match self {
            Self::Unlimited => Some(0),
            Self::Limited { cap_per_mille: 0 } => None,
            Self::Limited { cap_per_mille } => Some(
                airtime_ms
                    .saturating_mul(1_000)
                    .saturating_add(cap_per_mille as u64 - 1)
                    / cap_per_mille as u64,
            ),
        }
    }
}

pub struct AirtimeBudget {
    window_ms: u64,
    budget_permille: u64,
    sent: VecDeque<(u64, u64)>,
    announce_pacing: AnnouncePacing,
    announce_allowed_at_ms: u64,
}

impl AirtimeBudget {
    pub fn new(window_ms: u64, budget_permille: u64) -> Self {
        AirtimeBudget {
            window_ms,
            budget_permille,
            sent: VecDeque::new(),
            announce_pacing: AnnouncePacing::Unlimited,
            announce_allowed_at_ms: 0,
        }
    }

    pub fn with_announce_pacing(mut self, pacing: AnnouncePacing) -> Self {
        self.announce_pacing = pacing;
        if pacing.cooldown_after_send_ms(0).is_none() {
            self.announce_allowed_at_ms = u64::MAX;
        }
        self
    }

    pub fn announce_pacing(&self) -> AnnouncePacing {
        self.announce_pacing
    }

    pub fn allowance_ms(&self) -> u64 {
        self.window_ms * self.budget_permille / 1000
    }

    fn prune(&mut self, now_ms: u64) {
        let cutoff = now_ms.saturating_sub(self.window_ms);
        while let Some(&(start, dur)) = self.sent.front() {
            if start + dur <= cutoff {
                self.sent.pop_front();
            } else {
                break;
            }
        }
    }

    pub fn spent_ms(&mut self, now_ms: u64) -> u64 {
        self.prune(now_ms);
        let cutoff = now_ms.saturating_sub(self.window_ms);
        self.sent
            .iter()
            .map(|&(start, dur)| {
                let end = start + dur;
                end - start.max(cutoff).min(end)
            })
            .sum()
    }

    pub fn may_transmit(&mut self, now_ms: u64, duration_ms: u64) -> bool {
        duration_ms <= self.allowance_ms().saturating_sub(self.spent_ms(now_ms))
    }

    pub fn record(&mut self, start_ms: u64, duration_ms: u64) {
        self.sent.push_back((start_ms, duration_ms));
    }

    pub fn may_transmit_announce(&mut self, now_ms: u64, duration_ms: u64) -> bool {
        now_ms >= self.announce_allowed_at_ms && self.may_transmit(now_ms, duration_ms)
    }

    pub fn record_announce(&mut self, start_ms: u64, duration_ms: u64) {
        self.record(start_ms, duration_ms);
        self.announce_allowed_at_ms = self
            .announce_pacing
            .cooldown_after_send_ms(duration_ms)
            .map(|cooldown| start_ms.saturating_add(cooldown))
            .unwrap_or(u64::MAX);
    }

    pub fn next_slot(&mut self, now_ms: u64, duration_ms: u64) -> Option<u64> {
        if duration_ms > self.allowance_ms() {
            return None;
        }
        let mut t = now_ms;
        loop {
            if self.may_transmit(t, duration_ms) {
                return Some(t);
            }
            let &(start, dur) = self.sent.front()?;
            t = t.max(start + dur + self.window_ms);
        }
    }

    pub fn next_announce_slot(&mut self, now_ms: u64, duration_ms: u64) -> Option<u64> {
        self.announce_pacing.cooldown_after_send_ms(duration_ms)?;
        self.next_slot(now_ms, duration_ms)
            .map(|shared| shared.max(self.announce_allowed_at_ms))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn one_percent() -> AirtimeBudget {
        AirtimeBudget::new(3_600_000, 10)
    }

    #[test]
    fn fresh_budget_allows() {
        let mut b = one_percent();
        assert_eq!(b.allowance_ms(), 36_000);
        assert!(b.may_transmit(0, 36_000));
        assert!(!b.may_transmit(0, 36_001));
    }

    #[test]
    fn spending_reduces_allowance() {
        let mut b = one_percent();
        b.record(0, 30_000);
        assert!(b.may_transmit(30_000, 6_000));
        assert!(!b.may_transmit(30_000, 6_001));
    }

    #[test]
    fn budget_ages_out() {
        let mut b = one_percent();
        b.record(0, 36_000);
        assert!(!b.may_transmit(36_000, 1));
        assert!(b.may_transmit(3_636_000, 36_000));
    }

    #[test]
    fn straddling_send_counts_partially() {
        let mut b = one_percent();
        b.record(0, 20_000);
        assert_eq!(b.spent_ms(3_610_000), 10_000);
        assert!(b.may_transmit(3_610_000, 26_000));
        assert!(!b.may_transmit(3_610_000, 26_001));
    }

    #[test]
    fn next_slot_now_when_budget_free() {
        let mut b = one_percent();
        assert_eq!(b.next_slot(500, 1_000), Some(500));
    }

    #[test]
    fn next_slot_waits_for_ageout() {
        let mut b = one_percent();
        b.record(0, 36_000);
        let slot = b.next_slot(36_000, 36_000).unwrap();
        assert_eq!(slot, 3_636_000);
        assert!(b.may_transmit(slot, 36_000));
    }

    #[test]
    fn next_slot_impossible_duration() {
        let mut b = one_percent();
        assert_eq!(b.next_slot(0, 36_001), None);
    }

    #[test]
    fn announce_cap_spaces_by_modeled_airtime_without_weakening_shared_budget() {
        let mut b = AirtimeBudget::new(1_000, 200)
            .with_announce_pacing(AnnouncePacing::Limited { cap_per_mille: 100 });
        assert!(b.may_transmit_announce(0, 20));
        b.record_announce(0, 20);
        assert!(!b.may_transmit_announce(199, 20));
        assert_eq!(b.next_announce_slot(1, 20), Some(200));
        assert!(b.may_transmit_announce(200, 20));

        b.record(200, 180);
        assert!(!b.may_transmit_announce(400, 20));
    }

    #[test]
    fn announce_pacing_rounds_up_and_zero_cap_blocks_all_egress() {
        let pacing = AnnouncePacing::Limited { cap_per_mille: 333 };
        assert_eq!(pacing.cooldown_after_send_ms(1), Some(4));

        let mut b = AirtimeBudget::new(1_000, 1_000)
            .with_announce_pacing(AnnouncePacing::Limited { cap_per_mille: 0 });
        assert!(!b.may_transmit_announce(0, 1));
        assert_eq!(b.next_announce_slot(0, 1), None);
    }
}
