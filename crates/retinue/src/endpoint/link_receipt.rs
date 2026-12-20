use alloc::vec::Vec;

use std::io;
use std::time::Duration;

use crate::hash::AddressHash;
use crate::identity::Identity;
use crate::link::Inbound;

use super::entropy::next_iv;
use super::facts::{LinkDirection, LinkRemoteFact};
use super::resource_session::{
    PayloadMode, ResourceSession, ResourceTransferConfig, register_resource_session,
};
use super::runtime::{Endpoint, endpoint_closed};
use super::stream::write_chunk_for_mtu;

const TRAFFIC_TIMEOUT_FACTOR: u32 = 6;

const LINK_RECEIPT_FLOOR: Duration = Duration::from_secs(1);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LinkDelivery {
    Proved { elapsed: Duration },
    Answered(Vec<u8>),
    Unproved,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PayloadReceipt {
    pub mode: PayloadMode,
    pub delivery: LinkDelivery,
}

impl ResourceSession {
    pub async fn send_proved(&mut self, data: &[u8]) -> io::Result<LinkDelivery> {
        if data.len() > write_chunk_for_mtu(self.link.mtu()) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "link data exceeds one packet",
            ));
        }
        let packet = self.link.data_packet(data, &next_iv());
        let hash = packet.full_hash();
        let rtt = Duration::from_millis(self.timing().rtt);
        let sent_at = tokio::time::Instant::now();
        let deadline = sent_at + (rtt * TRAFFIC_TIMEOUT_FACTOR).max(LINK_RECEIPT_FLOOR);
        self.shared.send_on(self.iface, packet);
        loop {
            let packet = match tokio::time::timeout_at(deadline, self.packets.recv()).await {
                Ok(Some(packet)) => packet,
                Ok(None) | Err(_) => return Ok(LinkDelivery::Unproved),
            };
            if self.link.validate_proof(&packet) == Some(hash) {
                return Ok(LinkDelivery::Proved {
                    elapsed: sent_at.elapsed(),
                });
            }
            match self.link.receive(&packet) {
                Some(Inbound::Data(answer)) => return Ok(LinkDelivery::Answered(answer)),
                Some(Inbound::Close) => return Ok(LinkDelivery::Unproved),
                _ => {}
            }
        }
    }
}

impl Endpoint {
    pub async fn deliver_payload(
        &self,
        dest: AddressHash,
        peer: Identity,
        data: &[u8],
        config: ResourceTransferConfig,
    ) -> io::Result<PayloadReceipt> {
        let (link, iface, liveness) = self.establish(dest, peer).await?;
        let fits = data.len() <= write_chunk_for_mtu(link.mtu());
        let mut session = register_resource_session(
            &self.shared,
            link,
            iface,
            liveness,
            LinkDirection::Outbound,
            LinkRemoteFact {
                destination: Some(dest),
                identity: Some(peer),
            },
        )
        .ok_or_else(endpoint_closed)?;
        session.set_config(config);
        if fits {
            let delivery = session.send_proved(data).await?;
            return Ok(PayloadReceipt {
                mode: PayloadMode::Data,
                delivery,
            });
        }
        let started = tokio::time::Instant::now();
        session.publish(data).await?;
        Ok(PayloadReceipt {
            mode: PayloadMode::Resource,
            delivery: LinkDelivery::Proved {
                elapsed: started.elapsed(),
            },
        })
    }
}
