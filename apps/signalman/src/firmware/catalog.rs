use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::thread::JoinHandle;

use linkboy::catalog::newest::{self, Standing};
use linkboy::{
    Availability, BoardFamily, CatalogError, CatalogPackage, Fetch, FirmwareCache, FlashPackage,
    PackageIndex, PackageListing, PartSource,
};

use super::InstallerWake;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FirmwareVendor {
    Meshtastic,
    MeshCore,
}

impl FirmwareVendor {
    pub fn publisher(self) -> &'static str {
        match self {
            Self::Meshtastic => "Meshtastic",
            Self::MeshCore => "MeshCore",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RadioFirmware {
    pub vendor: FirmwareVendor,
    pub version: String,
    pub hw_model: Option<u32>,
    pub model: Option<String>,
}

impl RadioFirmware {
    pub fn board(&self) -> Option<BoardFamily> {
        match (self.vendor, self.hw_model) {
            (FirmwareVendor::Meshtastic, Some(69)) => Some(BoardFamily::T114),
            (FirmwareVendor::Meshtastic, Some(110)) => Some(BoardFamily::HeltecV4),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FirmwareOffer {
    pub package_id: String,
    pub publisher: String,
    pub version: String,
    pub byte_length: u64,
    pub sha256: Vec<String>,
    pub download_urls: Vec<String>,
    pub full_erase: bool,
}

impl FirmwareOffer {
    fn of(listing: &PackageListing) -> Self {
        let parts = listing.manifest.declared_parts();
        Self {
            package_id: listing.entry.package_id.clone(),
            publisher: listing.manifest.publisher.clone(),
            version: listing.manifest.version.clone(),
            byte_length: parts.iter().map(|part| part.byte_length).sum(),
            sha256: parts.iter().map(|part| part.sha256.clone()).collect(),
            download_urls: parts
                .iter()
                .filter_map(|part| match part.source() {
                    Some(PartSource::Download(url)) => Some(url.to_string()),
                    _ => None,
                })
                .collect(),
            full_erase: listing.manifest.full_erase,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FirmwareStanding {
    Listed {
        current: FirmwareOffer,
        newer: Option<FirmwareOffer>,
    },
    NotListed { reported: String },
    Unknown { reason: String },
}

pub struct FirmwareCatalog {
    index_path: PathBuf,
    index: PackageIndex,
    listings: Vec<PackageListing>,
    cache: FirmwareCache,
    fetcher: Option<Arc<dyn Fetch>>,
}

pub struct FirmwareDownloadWorker {
    package_id: String,
    handle: Option<JoinHandle<Result<FlashPackage, String>>>,
}

impl FirmwareDownloadWorker {
    pub fn package_id(&self) -> &str {
        &self.package_id
    }

    pub fn finished(&self) -> bool {
        self.handle.as_ref().is_none_or(JoinHandle::is_finished)
    }

    pub fn take(&mut self) -> Option<Result<FlashPackage, String>> {
        if !self.finished() {
            return None;
        }
        let handle = self.handle.take()?;
        Some(
            handle
                .join()
                .unwrap_or_else(|_| Err("the download worker panicked".into())),
        )
    }
}

impl FirmwareCatalog {
    pub fn load(path: impl AsRef<Path>) -> Result<Self, CatalogError> {
        let index_path = path.as_ref().to_path_buf();
        let index = PackageIndex::load(&index_path)?;
        let listings = index.listings(&index_path)?;
        Ok(Self {
            index_path,
            index,
            listings,
            cache: FirmwareCache::new(FirmwareCache::default_dir()),
            fetcher: None,
        })
    }

    pub fn with_cache(mut self, cache: FirmwareCache) -> Self {
        self.cache = cache;
        self
    }

    pub fn with_fetcher(mut self, fetcher: Arc<dyn Fetch>) -> Self {
        self.fetcher = Some(fetcher);
        self
    }

    pub fn with_https(self) -> Self {
        self.with_fetcher(Arc::new(linkboy::download::HttpsFetcher::new()))
    }

    pub fn needs_download(&self, package_id: &str) -> bool {
        self.listings
            .iter()
            .find(|listing| listing.entry.package_id == package_id)
            .is_some_and(|listing| {
                listing.availability == Availability::OnDemand
                    && listing.manifest.declared_parts().iter().any(|part| {
                        matches!(part.source(), Some(PartSource::Download(_)))
                            && !matches!(self.cache.cached(part), Ok(Some(_)))
                    })
            })
    }

    pub fn start_download(
        &self,
        package_id: &str,
        wake: InstallerWake,
    ) -> Result<FirmwareDownloadWorker, String> {
        let fetcher = self
            .fetcher
            .clone()
            .ok_or_else(|| "this catalog has no HTTPS client to download with".to_string())?;
        let (index, index_path, cache) = (
            self.index.clone(),
            self.index_path.clone(),
            self.cache.clone(),
        );
        let id = package_id.to_string();
        let handle = std::thread::Builder::new()
            .name("signalman-firmware-download".into())
            .spawn(move || {
                let result = index
                    .load_package_with(&index_path, &id, &cache, Some(fetcher.as_ref()))
                    .map_err(|error| error.to_string());
                (wake)();
                result
            })
            .map_err(|error| error.to_string())?;
        Ok(FirmwareDownloadWorker {
            package_id: package_id.to_string(),
            handle: Some(handle),
        })
    }

    pub fn packages(&self) -> &[CatalogPackage] {
        &self.index.packages
    }

    pub fn package(&self, package_id: &str) -> Option<&CatalogPackage> {
        self.index.package(package_id)
    }

    pub fn listings(&self) -> &[PackageListing] {
        &self.listings
    }

    pub fn offer(&self, package_id: &str) -> Option<FirmwareOffer> {
        self.listings
            .iter()
            .find(|listing| listing.entry.package_id == package_id)
            .map(FirmwareOffer::of)
    }

    pub fn load_package(&self, package_id: &str) -> Result<FlashPackage, CatalogError> {
        self.index.load_package_with(
            &self.index_path,
            package_id,
            &self.cache,
            self.fetcher.as_deref(),
        )
    }

    pub fn standing(
        &self,
        radio: Option<&RadioFirmware>,
        board: Option<BoardFamily>,
    ) -> FirmwareStanding {
        let Some(radio) = radio else {
            return FirmwareStanding::Unknown {
                reason: "the radio's firmware version was not read".into(),
            };
        };
        let board = board.or_else(|| radio.board());
        match newest::standing(
            &self.listings,
            radio.vendor.publisher(),
            board.as_ref(),
            Some(&radio.version),
        ) {
            Standing::Listed { current, newer } => FirmwareStanding::Listed {
                current: FirmwareOffer::of(current),
                newer: newer.map(FirmwareOffer::of),
            },
            Standing::NotListed { reported } => FirmwareStanding::NotListed { reported },
            Standing::Unknown { reason } => FirmwareStanding::Unknown { reason },
        }
    }
}
