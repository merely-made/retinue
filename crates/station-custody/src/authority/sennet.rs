use super::*;
use personae::{
    IdentityError, IdentityProvider,
    sennet::{SennetStationIdentity, SennetStationMaterial},
};

pub struct ReleasedSennetStation {
    pub identity: SennetStationIdentity,
    pub material: SennetStationMaterial,
    pub lease: StationCustodyLease,
}
impl DjinnStationAuthority {
    pub fn sennet_wallet(&self) -> Result<[u8; 32], CustodyClientError> {
        self.unlocked_station_wallet()
    }
    pub fn release_sennet(
        &self,
        device: DeviceId,
        realm: &str,
    ) -> Result<StationKeys, CustodyClientError> {
        let salt = personae::sennet::station_salt(device.as_uuid().as_bytes(), realm)
            .map_err(CustodyClientError::Release)?;
        self.released(vec![salt])
    }
    pub fn open_sennet(
        &self,
        device: DeviceId,
        realm: &str,
    ) -> Result<ReleasedSennetStation, CustodyClientError> {
        let wallet = self.sennet_wallet()?;
        let lease = StationCustodyLease::watch(self.clone(), wallet)?;
        let released = self.release_sennet(device, realm)?;
        let salt = personae::sennet::station_salt(device.as_uuid().as_bytes(), realm)
            .map_err(CustodyClientError::Release)?;
        if released.master_public_key().to_bytes() != wallet || !released.holds(&[salt]) {
            return Err(CustodyClientError::Release(
                IdentityError::DerivationFailed("Sennet release scope or wallet changed".into()),
            ));
        }
        let identity = SennetStationIdentity::derive(&released, device.as_uuid().as_bytes(), realm)
            .map_err(CustodyClientError::Release)?;
        let material = SennetStationMaterial::derive(&released, device.as_uuid().as_bytes(), realm)
            .map_err(CustodyClientError::Release)?;
        lease.check()?;
        Ok(ReleasedSennetStation {
            identity,
            material,
            lease,
        })
    }
}
