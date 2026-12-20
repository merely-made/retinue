use alloc::vec::Vec;

use std::io;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::announce::{self, ANNOUNCE_NONCE_LEN, AnnounceBlob, TimebaseGenerator};
use crate::destination::DestinationName;
use crate::hash::{AddressHash, NameHash};
use crate::identity::KEY_LEN;
use crate::packet::Packet;
use crate::ratchet::RatchetStore;

use super::entropy::fill_random;
use super::runtime::Endpoint;
use super::shared::Shared;
use super::single::ProofStrategy;

pub(super) struct Registered {
    pub(super) dest: AddressHash,
    pub(super) kind: RegistrationKind,
    pub(super) name: DestinationName,
    pub(super) app_data: Vec<u8>,
    pub(super) app_data_source: Option<AppDataSource>,
    pub(super) ratchets: Option<Arc<RatchetStore>>,
    pub(super) enforce_ratchets: bool,
    pub(super) proof_strategy: ProofStrategy,
}

pub(super) type AppDataSource = Arc<dyn Fn(u64) -> Vec<u8> + Send + Sync>;

pub(super) type RatchetPersistence =
    alloc::boxed::Box<dyn FnMut(AddressHash, &[u8]) -> io::Result<()> + Send>;

#[derive(Clone, Copy)]
pub(super) enum RegistrationKind {
    BestEffort,
    Reliable,
    Resource,
}

impl Shared {
    pub(super) fn registered_ratchets(&self, dest: AddressHash) -> Option<Arc<RatchetStore>> {
        self.registered
            .lock()
            .unwrap()
            .iter()
            .find(|registration| registration.dest == dest)?
            .ratchets
            .clone()
    }

    pub(super) fn advertised_ratchet(
        &self,
        dest: AddressHash,
        now_seconds: u64,
    ) -> Option<[u8; KEY_LEN]> {
        let store = self.registered_ratchets(dest)?;
        if !store.rotation_due(now_seconds as f64) {
            return store.current_public();
        }
        let mut persistence = self.ratchet_persistence.lock().unwrap();
        let store = self.registered_ratchets(dest)?;
        if store.rotation_due(now_seconds as f64)
            && let Ok(next) = self.commit_ratchets(
                &mut persistence,
                dest,
                RatchetStore::clone(&store),
                now_seconds,
            )
        {
            let public = next.current_public();
            if let Some(registration) = self
                .registered
                .lock()
                .unwrap()
                .iter_mut()
                .find(|registration| registration.dest == dest)
            {
                registration.ratchets = Some(next);
            }
            return public;
        }
        store.current_public()
    }

    fn commit_ratchets(
        &self,
        persistence: &mut Option<RatchetPersistence>,
        dest: AddressHash,
        mut ratchets: RatchetStore,
        now_seconds: u64,
    ) -> io::Result<Arc<RatchetStore>> {
        let now = now_seconds as f64;
        if ratchets.rotation_due(now) {
            let mut secret = [0; KEY_LEN];
            fill_random(&mut secret);
            ratchets
                .rotate_if_due(secret, now)
                .expect("whole host seconds are a finite timestamp");
        }
        if let Some(persist) = persistence {
            persist(dest, &ratchets.encode_snapshot(&self.identity))?;
        }
        Ok(Arc::new(ratchets))
    }

    pub(super) fn build_announce_at(
        &self,
        name: &DestinationName,
        ratchet: Option<&[u8; crate::announce::RATCHET_LEN]>,
        app_data: &[u8],
        source_seconds: u64,
    ) -> Packet {
        let destination = name.destination_hash(self.identity.public());
        let blob = self.next_announce_blob(destination, source_seconds);
        match self.own_network_stamp(destination) {
            Some(stamp) => announce::build_stamped(
                &self.identity,
                name.name_hash(),
                &blob,
                ratchet,
                app_data,
                stamp,
            ),
            None => announce::build(&self.identity, name.name_hash(), &blob, ratchet, app_data),
        }
    }

    fn next_announce_blob(&self, destination: AddressHash, source_seconds: u64) -> AnnounceBlob {
        let ordinal = self
            .announce_timebases
            .lock()
            .unwrap()
            .entry(destination)
            .or_insert_with(|| {
                TimebaseGenerator::host(0)
                    .expect("the host announce timebase starts within its wire range")
            })
            .next(source_seconds)
            .expect("host announce timebase is representable and not exhausted");
        let mut nonce = [0_u8; ANNOUNCE_NONCE_LEN];
        fill_random(&mut nonce);
        AnnounceBlob::mint(nonce, ordinal)
            .expect("TimebaseGenerator only returns timebases representable on the announce wire")
    }
}

impl Endpoint {
    pub fn register(&self, name: DestinationName, app_data: &[u8]) {
        self.register_with(name, app_data, RegistrationKind::BestEffort, None);
    }

    pub fn register_with_ratchets(
        &self,
        name: DestinationName,
        app_data: &[u8],
        ratchets: RatchetStore,
    ) -> io::Result<()> {
        self.register_ratcheted(name, app_data, RegistrationKind::BestEffort, ratchets)
    }

    pub fn register_reliable(&self, name: DestinationName, app_data: &[u8]) {
        self.register_with(name, app_data, RegistrationKind::Reliable, None);
    }

    pub fn register_resource(&self, name: DestinationName, app_data: &[u8]) {
        self.register_with(name, app_data, RegistrationKind::Resource, None);
    }

    pub fn register_resource_with_ratchets(
        &self,
        name: DestinationName,
        app_data: &[u8],
        ratchets: RatchetStore,
    ) -> io::Result<()> {
        self.register_ratcheted(name, app_data, RegistrationKind::Resource, ratchets)
    }

    pub fn set_ratchet_persistence(
        &self,
        persist: impl FnMut(AddressHash, &[u8]) -> io::Result<()> + Send + 'static,
    ) {
        *self.shared.ratchet_persistence.lock().unwrap() = Some(alloc::boxed::Box::new(persist));
    }

    pub fn is_registered(&self, name: &DestinationName) -> bool {
        self.with_registration(name, |_| Ok(())).is_ok()
    }

    pub fn current_ratchet_id(&self, name: &DestinationName) -> Option<NameHash> {
        self.shared
            .registered_ratchets(name.destination_hash(self.shared.identity.public()))?
            .current_id()
    }

    fn register_ratcheted(
        &self,
        name: DestinationName,
        app_data: &[u8],
        kind: RegistrationKind,
        ratchets: RatchetStore,
    ) -> io::Result<()> {
        let dest = name.destination_hash(self.shared.identity.public());
        let ratchets = {
            let mut persistence = self.shared.ratchet_persistence.lock().unwrap();
            self.shared.commit_ratchets(
                &mut persistence,
                dest,
                ratchets,
                host_announce_seconds(),
            )?
        };
        self.register_with(name, app_data, kind, Some(ratchets));
        Ok(())
    }

    fn register_with(
        &self,
        name: DestinationName,
        app_data: &[u8],
        kind: RegistrationKind,
        ratchets: Option<Arc<RatchetStore>>,
    ) {
        let dest = name.destination_hash(self.shared.identity.public());
        self.shared.registered.lock().unwrap().push(Registered {
            dest,
            kind,
            name: name.clone(),
            app_data: app_data.to_vec(),
            app_data_source: None,
            ratchets,
            enforce_ratchets: false,
            proof_strategy: ProofStrategy::None,
        });
        self.announce(&name, app_data);
    }

    pub fn update_ratchets(
        &self,
        name: &DestinationName,
        ratchets: RatchetStore,
    ) -> io::Result<()> {
        let dest = name.destination_hash(self.shared.identity.public());
        let not_registered =
            || io::Error::new(io::ErrorKind::NotFound, "destination is not registered");
        let app_data = {
            let mut persistence = self.shared.ratchet_persistence.lock().unwrap();
            if !self
                .shared
                .registered
                .lock()
                .unwrap()
                .iter()
                .any(|registration| registration.dest == dest)
            {
                return Err(not_registered());
            }
            let ratchets = self.shared.commit_ratchets(
                &mut persistence,
                dest,
                ratchets,
                host_announce_seconds(),
            )?;
            let mut registered = self.shared.registered.lock().unwrap();
            let registration = registered
                .iter_mut()
                .find(|registration| registration.dest == dest)
                .ok_or_else(not_registered)?;
            registration.ratchets = Some(ratchets);
            registration.app_data.clone()
        };
        self.announce(name, &app_data);
        Ok(())
    }

    pub fn set_app_data_source(
        &self,
        name: &DestinationName,
        source: impl Fn(u64) -> Vec<u8> + Send + Sync + 'static,
    ) -> io::Result<()> {
        let source: AppDataSource = Arc::new(source);
        self.with_registration(name, |registration| {
            registration.app_data_source = Some(source);
            Ok(())
        })
    }

    pub fn announce(&self, name: &DestinationName, app_data: &[u8]) {
        if super::network_stamps::announce_stamped(self, name, app_data) {
            return;
        }
        let pkt = self.build_announce_at(name, app_data, host_announce_seconds());
        self.shared.broadcast(pkt);
    }

    pub(super) fn build_announce_at(
        &self,
        name: &DestinationName,
        app_data: &[u8],
        source_seconds: u64,
    ) -> Packet {
        let dest = name.destination_hash(self.shared.identity.public());
        let ratchet = self.shared.advertised_ratchet(dest, source_seconds);
        self.shared
            .build_announce_at(name, ratchet.as_ref(), app_data, source_seconds)
    }

    pub(super) fn with_registration(
        &self,
        name: &DestinationName,
        change: impl FnOnce(&mut Registered) -> io::Result<()>,
    ) -> io::Result<()> {
        let dest = name.destination_hash(self.shared.identity.public());
        let mut registered = self.shared.registered.lock().unwrap();
        let registration = registered
            .iter_mut()
            .find(|registration| registration.dest == dest)
            .ok_or_else(|| {
                io::Error::new(io::ErrorKind::NotFound, "destination is not registered")
            })?;
        change(registration)
    }
}

pub(super) fn host_announce_seconds() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("host clock is before the Unix epoch")
        .as_secs()
}
