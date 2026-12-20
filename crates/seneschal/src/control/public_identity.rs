use ed25519_dalek::VerifyingKey;

pub const RETINUE_PUBLIC_IDENTITY_LEN: usize = 64;
const ED25519_OFFSET: usize = 32;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PublicIdentityError {
    Length,
    InvalidEd25519,
}

pub fn validate_retinue_public_identity(bytes: &[u8]) -> Result<(), PublicIdentityError> {
    let bytes: &[u8; RETINUE_PUBLIC_IDENTITY_LEN] =
        bytes.try_into().map_err(|_| PublicIdentityError::Length)?;
    let ed25519 = bytes[ED25519_OFFSET..]
        .try_into()
        .expect("the second half of a 64-byte identity is 32 bytes");
    VerifyingKey::from_bytes(ed25519).map_err(|_| PublicIdentityError::InvalidEd25519)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use ed25519_dalek::SigningKey;

    fn valid_identity(seed: u8) -> [u8; RETINUE_PUBLIC_IDENTITY_LEN] {
        let mut identity = [seed; RETINUE_PUBLIC_IDENTITY_LEN];
        identity[ED25519_OFFSET..].copy_from_slice(
            SigningKey::from_bytes(&[seed; 32])
                .verifying_key()
                .as_bytes(),
        );
        identity
    }

    #[test]
    fn accepts_arbitrary_x25519_bytes_and_a_valid_ed25519_half() {
        let identity = valid_identity(0x51);
        assert_eq!(validate_retinue_public_identity(&identity), Ok(()));
    }

    #[test]
    fn rejects_truncation_and_malformed_ed25519_without_touching_x25519_rules() {
        assert_eq!(
            validate_retinue_public_identity(&valid_identity(0x52)[..63]),
            Err(PublicIdentityError::Length)
        );
        let mut malformed = [0; RETINUE_PUBLIC_IDENTITY_LEN];
        malformed[ED25519_OFFSET..].fill(2);
        assert_eq!(
            validate_retinue_public_identity(&malformed),
            Err(PublicIdentityError::InvalidEd25519)
        );
    }
}
