use alloc::vec::Vec;

use std::io;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};

use crate::ifac::Ifac;
use crate::node::InterfaceMode;
use crate::transport;

use super::iface_stats::InterfaceStats;
use super::interface::{Iface, Interface, InterfaceId};
use super::mtu::HwMtu;
use super::queue::{OutboundPackets, OutboundQueues, QueueDepths, QueueWeights};
use super::runtime::Endpoint;
use super::shared::{Lifecycle, Shared};

pub(super) struct Attached {
    pub(super) id: InterfaceId,
    pub(super) outbound: OutboundPackets,
    pub(super) frame_limit: Arc<AtomicUsize>,
    pub(super) online: Arc<AtomicBool>,
    pub(super) registered: bool,
}

impl Shared {
    fn register_interface(&self, iface: Iface) -> bool {
        let state = self.lifecycle.lock().unwrap();
        if *state != Lifecycle::Running {
            return false;
        }
        let id = iface.id;
        self.write_diagnostic(|| {
            self.interfaces.lock().unwrap().push(iface);
            let evicted = self
                .announce_admission
                .lock()
                .unwrap()
                .attach_interface(id, self.announce_admission_now_ms());
            if let Some(evicted) = evicted {
                self.held_announces.lock().unwrap().purge(evicted);
            }
            (true, true)
        })
    }

    pub(super) fn add_interface(
        &self,
        max_frame_len: usize,
        ifac: Option<Ifac>,
        mode: InterfaceMode,
        online: bool,
        hw_mtu: HwMtu,
    ) -> Attached {
        let id = self.next_iface_id.fetch_add(1, Ordering::Relaxed);
        let wire_overhead = ifac.as_ref().map_or(0, Ifac::size);
        let queues = Arc::new(OutboundQueues::new(
            self.queue_weights(),
            self.queue_depths(),
        ));
        let frame_limit = Arc::new(AtomicUsize::new(
            hw_mtu.frame_limit(max_frame_len, wire_overhead),
        ));
        let online = Arc::new(AtomicBool::new(online));
        let stats = Arc::new(InterfaceStats::default());
        let registered = self.register_interface(Iface {
            id,
            outbound: Arc::clone(&queues),
            frame_limit: Arc::clone(&frame_limit),
            wire_overhead,
            link_mtu_ceiling: None,
            hw_mtu,
            mode,
            online: Arc::clone(&online),
            unsendable: AtomicU64::new(0),
            stats: Arc::clone(&stats),
        });
        if !registered {
            queues.close();
        }
        Attached {
            id,
            outbound: OutboundPackets {
                queues,
                delivery_in_flight: false,
                ifac,
                frame_limit: Arc::clone(&frame_limit),
                stats,
            },
            frame_limit,
            online,
            registered,
        }
    }

    pub(super) fn with_iface<T>(
        &self,
        id: InterfaceId,
        read: impl FnOnce(&Iface) -> T,
    ) -> Option<T> {
        self.interfaces
            .lock()
            .unwrap()
            .iter()
            .find(|iface| iface.id == id)
            .map(read)
    }

    pub(super) fn forget_interface(&self, id: InterfaceId) {
        self.write_diagnostic(|| {
            let mut interfaces = self.interfaces.lock().unwrap();
            let removed = if let Some(index) = interfaces.iter().position(|iface| iface.id == id) {
                let iface = interfaces.swap_remove(index);
                iface.outbound.close();
                true
            } else {
                false
            };
            drop(interfaces);
            self.first_hop_airtime_ms.lock().unwrap().remove(&id);
            self.iface_policies.lock().unwrap().remove(&id);
            let routes_removed = {
                let mut paths = self.path_table.lock().unwrap();
                let before = paths.len();
                transport::forget_interface(&mut *paths, id, |entry| [entry.iface, entry.iface]);
                paths.len() != before
            };
            let mut bridges = self.link_transport.lock().unwrap();
            transport::forget_interface(&mut *bridges, id, |bridge| [bridge.from, bridge.out]);
            drop(bridges);
            self.forget_reverse_via(id);
            self.forget_rebroadcasts_on(id);
            self.announce_admission.lock().unwrap().forget_interface(id);
            self.held_announces.lock().unwrap().purge(id);
            self.held_release_wake.notify_waiters();
            ((), removed || routes_removed)
        });
        self.tunnel_interface_lost(id);
    }

    pub(super) fn interface_mode(&self, id: InterfaceId) -> InterfaceMode {
        self.with_iface(id, |iface| iface.mode)
            .unwrap_or(InterfaceMode::Full)
    }

    fn queue_weights(&self) -> QueueWeights {
        self.routing.lock().unwrap().queue_weights
    }

    fn queue_depths(&self) -> QueueDepths {
        self.routing.lock().unwrap().queue_depths
    }

    pub(super) fn link_mtu_on(&self, iface: InterfaceId) -> Option<u32> {
        self.with_iface(iface, Iface::link_mtu)
    }

    pub(super) fn broadcast_link_targets(&self) -> Vec<(InterfaceId, u32)> {
        let policies = self.iface_policies.lock().unwrap().clone();
        self.interfaces
            .lock()
            .unwrap()
            .iter()
            .filter(|i| {
                i.online.load(Ordering::Acquire)
                    && policies.get(&i.id).copied().unwrap_or_default().outgoing
            })
            .map(|i| (i.id, i.link_mtu()))
            .collect()
    }

    pub(super) fn signals_mtu(&self, iface: InterfaceId) -> Option<bool> {
        self.with_iface(iface, |i| i.hw_mtu.signalled())
    }
}

impl Endpoint {
    pub fn attach_interface(&self) -> Interface {
        self.attach_interface_with_frame_limit(crate::packet::MTU)
            .expect("the Reticulum protocol MTU is a valid interface frame limit")
    }

    #[cfg(all(feature = "auto", unix))]
    pub(crate) fn spawn_carrier<F>(&self, task: F) -> io::Result<()>
    where
        F: core::future::Future<Output = ()> + Send + 'static,
    {
        use super::runtime::{endpoint_closed, track};
        track(&self.shared, task)
            .then_some(())
            .ok_or_else(endpoint_closed)
    }

    pub fn detach_interface(&self, id: InterfaceId) {
        self.shared.forget_interface(id);
    }

    pub fn set_interface_mode(&self, id: InterfaceId, mode: InterfaceMode) -> bool {
        self.shared
            .interfaces
            .lock()
            .unwrap()
            .iter_mut()
            .find(|iface| iface.id == id)
            .map(|iface| iface.mode = mode)
            .is_some()
    }

    pub fn attach_interface_with_frame_limit(&self, max_frame_len: usize) -> io::Result<Interface> {
        self.attach_interface_access(max_frame_len, None)
    }

    pub fn attach_interface_with_ifac(
        &self,
        max_frame_len: usize,
        ifac: Ifac,
    ) -> io::Result<Interface> {
        self.attach_interface_access(max_frame_len, Some(ifac))
    }

    pub fn attach_interface_with_hw_mtu(
        &self,
        hw_mtu: HwMtu,
        ifac: Option<Ifac>,
    ) -> io::Result<Interface> {
        self.attach_access(usize::MAX, ifac, hw_mtu.checked()?)
    }

    fn attach_interface_access(
        &self,
        max_frame_len: usize,
        ifac: Option<Ifac>,
    ) -> io::Result<Interface> {
        self.attach_access(max_frame_len, ifac, HwMtu::Protocol)
    }

    fn attach_access(
        &self,
        max_frame_len: usize,
        ifac: Option<Ifac>,
        hw_mtu: HwMtu,
    ) -> io::Result<Interface> {
        let wire_overhead = ifac.as_ref().map_or(0, Ifac::size);
        if max_frame_len < crate::packet::HEADER_MIN_LEN + wire_overhead {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "interface frame limit cannot hold a Reticulum header and access code",
            ));
        }
        let attached =
            self.shared
                .add_interface(max_frame_len, ifac, InterfaceMode::Full, true, hw_mtu);
        Ok(Interface {
            id: attached.id,
            inbound: self.shared.inbound_queue.clone(),
            frame_limit: attached.frame_limit,
            ifac: attached.outbound.ifac.clone(),
            stats: Arc::clone(&attached.outbound.stats),
            outbound: attached.outbound,
            dropped: Arc::new(AtomicU64::new(0)),
        })
    }

    pub fn interface_online(&self, id: InterfaceId) -> bool {
        self.shared
            .with_iface(id, |iface| iface.online.load(Ordering::Acquire))
            .unwrap_or(false)
    }

    pub fn interface_count(&self) -> usize {
        self.shared.interfaces.lock().unwrap().len()
    }

    pub fn interface_ids(&self) -> Vec<InterfaceId> {
        let mut interfaces: Vec<_> = self
            .shared
            .interfaces
            .lock()
            .unwrap()
            .iter()
            .map(|interface| interface.id)
            .collect();
        interfaces.sort_unstable();
        interfaces
    }
}
