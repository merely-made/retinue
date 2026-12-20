use heapless::Vec as BoundedVec;

use super::{
    InterruptionPermission, InterruptionReport, LINK_IDLE_TIMEOUT, Node, PauseAssessment,
    SessionExpiryReport, SessionLossNotPermitted,
};
use crate::hash::AddressHash;

impl<const PEERS: usize, const ACTIONS: usize, const LINKS: usize, const ROUTES: usize>
    Node<PEERS, ACTIONS, LINKS, ROUTES>
{
    pub fn force_interrupt(
        &mut self,
        permission: InterruptionPermission,
        mut iv: impl FnMut() -> [u8; crate::token::IV_LEN],
    ) -> Result<InterruptionReport<LINKS, ROUTES>, SessionLossNotPermitted> {
        if permission != InterruptionPermission::AllowSessionLoss {
            return Err(SessionLossNotPermitted);
        }
        let mut report = InterruptionReport {
            closed_links: BoundedVec::new(),
            close_packets: BoundedVec::new(),
            pending_links: BoundedVec::new(),
            inbound_resources: BoundedVec::new(),
            outbound_resources: BoundedVec::new(),
            transit_bridges: BoundedVec::new(),
        };
        for (link, _, _) in &self.links {
            report.closed_links.push(link.id()).expect("link bound");
            report
                .close_packets
                .push(link.close_packet(&iv()))
                .expect("link bound");
        }
        for (pending, _, _, _) in &self.pending {
            report
                .pending_links
                .push(pending.link_id())
                .expect("pending bound");
        }
        for (id, _, _) in &self.receivers {
            report.inbound_resources.push(*id).expect("receiver bound");
        }
        for (id, _, _) in &self.senders {
            report.outbound_resources.push(*id).expect("sender bound");
        }
        for bridge in &self.bridges {
            report
                .transit_bridges
                .push(bridge.key)
                .expect("bridge bound");
        }
        self.links.clear();
        self.pending.clear();
        self.receivers.clear();
        self.senders.clear();
        self.bridges.clear();
        Ok(report)
    }

    pub fn pause_assessment(&self) -> PauseAssessment {
        let mut earliest_link_expiry: Option<u64> = None;
        let mut latest_link_activity: Option<u64> = None;
        let mut link_expiry_overflow = false;
        for (_, _, liveness) in &self.links {
            let last_seen = liveness.last_inbound();
            latest_link_activity = Some(match latest_link_activity {
                Some(current) => current.max(last_seen),
                None => last_seen,
            });
            match last_seen.checked_add(LINK_IDLE_TIMEOUT) {
                Some(idle) => {
                    let expiry = liveness.teardown_at().map_or(idle, |at| at.min(idle));
                    earliest_link_expiry = Some(match earliest_link_expiry {
                        Some(current) => current.min(expiry),
                        None => expiry,
                    });
                }
                None => link_expiry_overflow = true,
            }
        }
        PauseAssessment {
            pending_handshakes: self.pending.len(),
            inbound_resources: self.receivers.len(),
            outbound_resources: self.senders.len(),
            transit_bridges: self.bridges.len(),
            earliest_link_expiry,
            latest_link_activity,
            link_expiry_overflow,
        }
    }

    pub fn expire_sessions(&mut self, now: u64) -> SessionExpiryReport<LINKS> {
        let mut report = SessionExpiryReport {
            pending_links: self.expire_link_requests(now),
            ..Default::default()
        };
        self.links.retain(|(link, _, liveness)| {
            let expired = now.saturating_sub(liveness.last_inbound()) >= LINK_IDLE_TIMEOUT;
            if expired {
                let _ = report.links.push(link.id());
            }
            !expired
        });
        self.expired_links = self.expired_links.saturating_add(report.links.len() as u16);
        self.receivers.retain(|(id, _, _)| {
            let keep = self.links.iter().any(|(link, _, _)| link.id() == *id);
            if !keep {
                let _ = report.inbound_resources.push(*id);
            }
            keep
        });
        self.senders.retain(|(id, _, _)| {
            let keep = self.links.iter().any(|(link, _, _)| link.id() == *id);
            if !keep {
                let _ = report.outbound_resources.push(*id);
            }
            keep
        });
        report
    }

    pub(super) fn expire_link_requests(&mut self, now: u64) -> BoundedVec<AddressHash, LINKS> {
        let mut expired_ids = BoundedVec::new();
        self.pending.retain(|(attempt, _, deadline, _)| {
            let expired = now >= *deadline;
            if expired {
                let _ = expired_ids.push(attempt.link_id());
            }
            !expired
        });
        self.expired_link_requests = self
            .expired_link_requests
            .saturating_add(expired_ids.len() as u16);
        expired_ids
    }
}
