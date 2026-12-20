use std::io;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::address_book::{CleanReceipt, RestoreReceipt, Retention};
use crate::hash::AddressHash;

use super::runtime::Endpoint;
use super::shared::Shared;

pub(super) const KNOWN_DESTINATIONS_INTERVAL: Duration = Duration::from_secs(5 * 60);

const RETENTION: Retention = Retention::rns(1_000);

pub(super) type BookPersistence = alloc::boxed::Box<dyn FnMut(&[u8]) -> io::Result<()> + Send>;

pub(super) fn book_clock_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| {
            since.as_millis().min(u128::from(u64::MAX)) as u64
        })
}

impl Shared {
    pub(super) fn mark_destination_used(&self, destination: AddressHash) {
        self.address_book
            .lock()
            .unwrap()
            .mark_used(destination, book_clock_ms());
    }

    pub(super) fn clean_and_persist_book(&self) -> io::Result<CleanReceipt> {
        let in_use = self.destinations_in_use();
        let mut persistence = self.book_persistence.lock().unwrap();
        let (receipt, snapshot) = {
            let mut book = self.address_book.lock().unwrap();
            let receipt = book.clean(book_clock_ms(), &RETENTION, |d| in_use.contains(&d));
            self.network_stamps
                .lock()
                .unwrap()
                .peer_costs
                .retain(|destination, _| book.knows(*destination));
            let snapshot = persistence
                .is_some()
                .then(|| book.encode_snapshot(&self.identity));
            (receipt, snapshot)
        };
        if let (Some(persist), Some(snapshot)) = (persistence.as_mut(), snapshot) {
            persist(&snapshot)?;
        }
        Ok(receipt)
    }
}

impl Endpoint {
    pub fn set_address_book_persistence(
        &self,
        persist: impl FnMut(&[u8]) -> io::Result<()> + Send + 'static,
    ) {
        *self.shared.book_persistence.lock().unwrap() = Some(alloc::boxed::Box::new(persist));
    }

    pub fn persist_address_book(&self) -> io::Result<CleanReceipt> {
        self.shared.clean_and_persist_book()
    }

    pub fn restore_address_book(&self, snapshot: &[u8]) -> io::Result<RestoreReceipt> {
        self.shared
            .address_book
            .lock()
            .unwrap()
            .restore(snapshot, self.shared.identity.public())
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))
    }

    pub fn retain_destination(&self, destination: AddressHash, retained: bool) -> bool {
        self.shared.address_book.lock().unwrap().set_retained(
            destination,
            retained,
            book_clock_ms(),
        )
    }
}
