use std::path::Path;

use super::{CatalogError, CatalogPackage, PackageIndex};
use crate::download::{Fetch, FirmwareCache};
use crate::package::{FlashPackage, FlashPackageManifest};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Availability {
    Verified,
    OnDemand,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PackageListing {
    pub entry: CatalogPackage,
    pub manifest: FlashPackageManifest,
    pub availability: Availability,
}

impl PackageIndex {
    pub fn listings(
        &self,
        index_path: impl AsRef<Path>,
    ) -> Result<Vec<PackageListing>, CatalogError> {
        self.validate()?;
        let parent = index_path
            .as_ref()
            .parent()
            .unwrap_or_else(|| Path::new("."));
        self.packages
            .iter()
            .map(|entry| {
                let manifest_path = parent.join(&entry.manifest);
                let package_error = |source| CatalogError::Package {
                    package_id: entry.package_id.clone(),
                    source,
                };
                let manifest = FlashPackageManifest::load(&manifest_path).map_err(package_error)?;
                let availability = if manifest.has_downloads() {
                    Availability::OnDemand
                } else {
                    FlashPackage::load(&manifest_path).map_err(package_error)?;
                    Availability::Verified
                };
                if manifest.package_id != entry.package_id {
                    return Err(CatalogError::Invalid(format!(
                        "catalog package {:?} names manifest package {:?}",
                        entry.package_id, manifest.package_id
                    )));
                }
                if manifest.publisher != entry.firmware_publisher {
                    return Err(CatalogError::Invalid(format!(
                        "catalog package {:?} names firmware publisher {:?}, but its manifest says {:?}",
                        entry.package_id, entry.firmware_publisher, manifest.publisher
                    )));
                }
                Ok(PackageListing {
                    entry: entry.clone(),
                    manifest,
                    availability,
                })
            })
            .collect()
    }

    pub fn load_package_with(
        &self,
        index_path: impl AsRef<Path>,
        package_id: &str,
        cache: &FirmwareCache,
        fetcher: Option<&dyn Fetch>,
    ) -> Result<FlashPackage, CatalogError> {
        let index_path = index_path.as_ref();
        self.listings(index_path)?;
        let entry = self.package(package_id).ok_or_else(|| {
            CatalogError::Invalid(format!("package {package_id:?} is not in the index"))
        })?;
        let parent = index_path.parent().unwrap_or_else(|| Path::new("."));
        crate::download::load_package(parent.join(&entry.manifest), cache, fetcher).map_err(
            |source| CatalogError::Download {
                package_id: entry.package_id.clone(),
                source,
            },
        )
    }
}
