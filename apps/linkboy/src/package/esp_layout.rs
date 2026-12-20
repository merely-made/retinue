use super::{FirmwarePartKind, PackageError, VerifiedPackagePart};

pub(crate) const ESP_IMAGE_MAGIC: u8 = 0xE9;

pub(super) fn validate_esp_merged(parts: &[VerifiedPackagePart]) -> Result<(), PackageError> {
    for part in parts {
        if part.declaration().kind == FirmwarePartKind::MergedImage
            && part.bytes().first() != Some(&ESP_IMAGE_MAGIC)
        {
            return Err(PackageError::InvalidField(format!(
                "merged image {} does not start with the ESP image magic 0xE9",
                part.path().display()
            )));
        }
    }
    Ok(())
}
