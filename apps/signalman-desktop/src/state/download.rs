use signalman::comms_adapter::comms::ProtocolKind;
use signalman::{FirmwareDownloadWorker, FirmwareStanding, RadioFirmware};

use super::DesktopState;

impl DesktopState {
    pub fn begin_firmware_download(&mut self, worker: FirmwareDownloadWorker, note: String) {
        self.firmware_download = Some(worker);
        self.firmware_download_note = Some(note);
        self.refusal.clear();
    }

    pub fn firmware_download_finished(&self) -> bool {
        self.firmware_download
            .as_ref()
            .is_some_and(FirmwareDownloadWorker::finished)
    }

    pub fn finish_firmware_download(&mut self) {
        let Some(result) = self.firmware_download.as_mut().and_then(|w| w.take()) else {
            return;
        };
        self.firmware_download = None;
        self.firmware_download_note = None;
        match result {
            Ok(package) => match self.installer.choose_firmware(package) {
                Ok(()) => self.refusal.clear(),
                Err(error) => self.refuse(&error),
            },
            Err(error) => self.refuse_with(vec![error]),
        }
    }

    pub fn companion_standing(&self, protocol: ProtocolKind) -> Option<FirmwareStanding> {
        let firmware = self.companion_firmware(protocol)?;
        Some(match &self.catalog {
            Some(catalog) => catalog.standing(Some(firmware), self.selected_board_family.clone()),
            None => FirmwareStanding::Unknown {
                reason: "no verified package catalog is loaded".into(),
            },
        })
    }

    pub fn companion_firmware(&self, protocol: ProtocolKind) -> Option<&RadioFirmware> {
        self.companion_firmware
            .iter()
            .find(|(kind, _)| *kind == protocol)
            .map(|(_, firmware)| firmware)
    }

    pub fn choose_package_id(&mut self, package_id: &str) {
        let index = self.catalog.as_ref().and_then(|catalog| {
            catalog
                .packages()
                .iter()
                .position(|package| package.package_id == package_id)
        });
        if let Some(index) = index {
            self.select_package(index);
            self.message_notice = Some(format!(
                "{package_id} is chosen. Disconnect the radio, put it in its bootloader, and review it on the Devices pages."
            ));
        }
    }
}
