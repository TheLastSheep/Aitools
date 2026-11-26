//! X25519 static keypairs (`SPEC-018-R5.3`).

use std::fmt;

use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine as _;
use curve25519_dalek::montgomery::MontgomeryPoint;

use crate::error::{random_bytes, RelayError, Result};

/// A Noise static X25519 keypair. `Debug` never prints the private key.
#[derive(Clone, PartialEq, Eq)]
pub struct StaticKeypair {
    private: [u8; 32],
    public: [u8; 32],
}

impl StaticKeypair {
    /// Generates a fresh keypair from the OS random source.
    ///
    /// # Errors
    ///
    /// Returns [`RelayError::Random`] if the OS random source fails.
    pub fn generate() -> Result<Self> {
        Ok(Self::from_private(random_bytes::<32>()?))
    }

    /// Builds the keypair for a 32-byte private scalar (X25519 clamping applies).
    #[must_use]
    pub fn from_private(private: [u8; 32]) -> Self {
        let public = MontgomeryPoint::mul_base_clamped(private).to_bytes();
        Self { private, public }
    }

    /// Serializes the private key for an OS Keychain / Keystore entry (`INV-SEC-03`).
    #[must_use]
    pub fn to_secret(&self) -> String {
        URL_SAFE_NO_PAD.encode(self.private)
    }

    /// Restores a keypair from [`StaticKeypair::to_secret`] output.
    ///
    /// # Errors
    ///
    /// Returns [`RelayError::InvalidPairing`] if the text is not base64url of 32 bytes.
    pub fn from_secret(secret: &str) -> Result<Self> {
        let bytes = URL_SAFE_NO_PAD
            .decode(secret.trim())
            .map_err(|_| RelayError::InvalidPairing("key encoding"))?;
        let private: [u8; 32] = bytes
            .try_into()
            .map_err(|_| RelayError::InvalidPairing("key length"))?;
        Ok(Self::from_private(private))
    }

    /// The X25519 public key.
    #[must_use]
    pub fn public(&self) -> [u8; 32] {
        self.public
    }

    pub(crate) fn private(&self) -> &[u8; 32] {
        &self.private
    }
}

impl fmt::Debug for StaticKeypair {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("StaticKeypair")
            .field("public", &URL_SAFE_NO_PAD.encode(self.public))
            .field("private", &"<redacted>")
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spec_018_r5_derived_public_matches_snow_and_secret_round_trips() -> Result<()> {
        let params = "Noise_IK_25519_ChaChaPoly_SHA256"
            .parse()
            .map_err(crate::error::noise)?;
        let kp = snow::Builder::new(params)
            .generate_keypair()
            .map_err(crate::error::noise)?;
        let private: [u8; 32] = kp.private.try_into().map_err(|_| RelayError::Random)?;
        let ours = StaticKeypair::from_private(private);
        assert_eq!(ours.public().as_slice(), kp.public.as_slice());
        let restored = StaticKeypair::from_secret(&ours.to_secret())?;
        assert_eq!(restored, ours);
        assert!(!format!("{ours:?}").contains(&ours.to_secret()));
        assert!(StaticKeypair::from_secret("AAAA").is_err());
        Ok(())
    }
}
