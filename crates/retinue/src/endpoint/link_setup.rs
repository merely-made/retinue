use alloc::vec::Vec;

use std::io;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use tokio::io::AsyncWriteExt;
use tokio::sync::oneshot;

use crate::hash::AddressHash;
use crate::identity::Identity;
use crate::link::{self, Link, LinkMode, LinkTrailer};
use crate::link_liveness::Liveness;
use crate::request::{Request, Response};

use super::entropy::next_iv;
use super::facts::{LinkDirection, LinkRemoteFact};
use super::interface::InterfaceId;
use super::reliable_driver::register_reliable_stream;
use super::resource_requests::ReceivedRawResponse;
use super::resource_session::{
    PayloadMode, ResourceSession, ResourceTransferConfig, register_resource_session,
};
use super::runtime::{Endpoint, endpoint_closed};
use super::shared::Shared;
use super::stream::{LinkStream, register_stream, write_chunk_for_mtu};

impl Endpoint {
    pub async fn open(&self, dest: AddressHash, peer: Identity) -> io::Result<LinkStream> {
        let (link, iface, liveness) = self.establish(dest, peer).await?;
        register_stream(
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
        .ok_or_else(endpoint_closed)
    }

    pub async fn open_reliable(&self, dest: AddressHash, peer: Identity) -> io::Result<LinkStream> {
        let (link, iface, liveness) = self.establish(dest, peer).await?;
        register_reliable_stream(
            &self.shared,
            link,
            iface,
            liveness,
            Some(peer),
            LinkDirection::Outbound,
            LinkRemoteFact {
                destination: Some(dest),
                identity: Some(peer),
            },
        )
        .ok_or_else(endpoint_closed)
    }

    pub async fn open_resource(
        &self,
        dest: AddressHash,
        peer: Identity,
    ) -> io::Result<ResourceSession> {
        let (link, iface, liveness) = self.establish(dest, peer).await?;
        register_resource_session(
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
        .ok_or_else(endpoint_closed)
    }

    pub async fn publish_resource(
        &self,
        dest: AddressHash,
        peer: Identity,
        data: &[u8],
    ) -> io::Result<()> {
        self.publish_resource_with_config(dest, peer, data, ResourceTransferConfig::default())
            .await
    }

    pub async fn publish_resource_with_config(
        &self,
        dest: AddressHash,
        peer: Identity,
        data: &[u8],
        config: ResourceTransferConfig,
    ) -> io::Result<()> {
        let mut session = self.open_resource(dest, peer).await?;
        session.set_config(config);
        session.publish(data).await
    }

    pub async fn send_payload(
        &self,
        dest: AddressHash,
        peer: Identity,
        data: &[u8],
    ) -> io::Result<PayloadMode> {
        self.send_payload_with_config(dest, peer, data, ResourceTransferConfig::default())
            .await
    }

    pub async fn send_payload_with_config(
        &self,
        dest: AddressHash,
        peer: Identity,
        data: &[u8],
        config: ResourceTransferConfig,
    ) -> io::Result<PayloadMode> {
        let (link, iface, liveness) = self.establish(dest, peer).await?;
        if data.len() <= write_chunk_for_mtu(link.mtu()) {
            let mut stream = register_stream(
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
            stream.write_all(data).await?;
            stream.shutdown().await?;
            drop(stream);
            Ok(PayloadMode::Data)
        } else {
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
            session.publish(data).await?;
            Ok(PayloadMode::Resource)
        }
    }

    pub async fn request(
        &self,
        dest: AddressHash,
        peer: Identity,
        request: &Request,
    ) -> io::Result<Response> {
        let mut session = self.open_resource(dest, peer).await?;
        session.request(request).await
    }

    pub async fn request_raw(
        &self,
        dest: AddressHash,
        peer: Identity,
        packed_request: &[u8],
    ) -> io::Result<ReceivedRawResponse> {
        let mut session = self.open_resource(dest, peer).await?;
        session.request_raw(packed_request).await
    }

    pub async fn fetch_resource(&self, dest: AddressHash, peer: Identity) -> io::Result<Vec<u8>> {
        self.fetch_resource_with_config(dest, peer, ResourceTransferConfig::default())
            .await
    }

    pub async fn fetch_resource_with_config(
        &self,
        dest: AddressHash,
        peer: Identity,
        config: ResourceTransferConfig,
    ) -> io::Result<Vec<u8>> {
        let mut session = self.open_resource(dest, peer).await?;
        session.set_config(config);
        session.fetch().await
    }

    fn link_setup_timeout(&self, dest: AddressHash) -> Duration {
        let route = self.route_to(dest);
        let first_hop = match route {
            Some((iface, _)) => self.shared.first_hop_airtime(iface),
            None => self
                .shared
                .first_hop_airtimes()
                .into_values()
                .max()
                .unwrap_or(0),
        };
        let hops = route.map_or(0, |(_, hops)| hops);
        Duration::from_millis(crate::node::link_request_timeout(hops).saturating_add(first_hop))
    }

    pub(super) async fn establish(
        &self,
        dest: AddressHash,
        peer: Identity,
    ) -> io::Result<(Link, InterfaceId, Liveness)> {
        if !self.shared.is_running() {
            return Err(endpoint_closed());
        }
        let ephemeral = super::network_stamps::link_seed(&self.shared, dest).await?;
        let route = self.shared.path_iface(dest);
        let broadcast = if route.is_none() {
            self.shared.broadcast_link_targets()
        } else {
            Vec::new()
        };
        let path_mtu = route
            .and_then(|iface| self.shared.link_mtu_on(iface))
            .unwrap_or_else(|| {
                broadcast
                    .iter()
                    .fold(crate::packet::MTU as u32, |mtu, (_, cap)| mtu.min(*cap))
            });
        let link_mtu = self.shared.link_mtu.load(Ordering::Relaxed).min(path_mtu);
        let (pending, request) = link::PendingLink::open(
            dest,
            peer,
            &ephemeral,
            LinkTrailer {
                mode: LinkMode::Aes256Cbc,
                mtu: link_mtu,
            },
        );

        let link_id = pending.link_id();
        let (tx, rx) = oneshot::channel();
        self.shared.pending.lock().unwrap().insert(link_id, tx);
        self.shared
            .pending_links
            .lock()
            .unwrap()
            .insert(link_id, pending);
        let mut guard = PendingGuard {
            shared: Arc::clone(&self.shared),
            link_id,
            armed: true,
        };

        let send_request = || {
            match route {
                Some(iface) => self.shared.send_on(iface, request.clone()),
                None => {
                    for (iface, _) in &broadcast {
                        self.shared.push_to(
                            *iface,
                            request.clone(),
                            super::queue::TrafficClass::Control,
                        );
                    }
                }
            }
            Instant::now()
        };
        let setup_timeout = self.link_setup_timeout(dest);
        let sent_at = tokio::time::Instant::now();
        send_request();

        let deadline = tokio::time::sleep(setup_timeout);
        let closed = self.shared.closed_notify.notified();
        tokio::pin!(deadline);
        tokio::pin!(rx);
        tokio::pin!(closed);
        if self.shared.is_closed() {
            return Err(endpoint_closed());
        }

        tokio::select! {
            result = &mut rx => match result {
                Ok((link, iface)) => {
                    guard.armed = false;
                    self.shared.prove_path_alive(dest);
                    if self.shared.is_running() {
                        let rtt = sent_at.elapsed();
                        self.shared
                            .send_on(iface, link.rtt_packet(rtt.as_secs_f32(), &next_iv()));
                        let rtt_ms = rtt.as_millis().min(u128::from(u64::MAX)) as u64;
                        let liveness =
                            Liveness::initiator(rtt_ms, self.shared.link_clock_ms());
                        Ok((link, iface, liveness))
                    } else {
                        self.shared.send_on(iface, link.close_packet(&next_iv()));
                        Err(endpoint_closed())
                    }
                }
                Err(_) => Err(io::Error::new(
                    io::ErrorKind::ConnectionReset,
                    "link setup dropped",
                )),
            },
            _ = &mut deadline => {
                if !self.shared.routing.lock().unwrap().forward_packets {
                    self.shared.forget_path(dest);
                    self.request_path(dest);
                }
                Err(io::Error::new(io::ErrorKind::TimedOut, LinkSetupTimedOut))
            }
            _ = &mut closed => Err(endpoint_closed()),
        }
    }
}

#[derive(Debug)]
pub struct LinkSetupTimedOut;

impl core::fmt::Display for LinkSetupTimedOut {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str("link setup timed out")
    }
}

impl std::error::Error for LinkSetupTimedOut {}

pub fn is_link_setup_timeout(error: &io::Error) -> bool {
    error
        .get_ref()
        .is_some_and(|inner| inner.is::<LinkSetupTimedOut>())
}

struct PendingGuard {
    shared: Arc<Shared>,
    link_id: AddressHash,
    armed: bool,
}

impl Drop for PendingGuard {
    fn drop(&mut self) {
        if self.armed {
            self.shared.pending.lock().unwrap().remove(&self.link_id);
            self.shared
                .pending_links
                .lock()
                .unwrap()
                .remove(&self.link_id);
        }
    }
}
