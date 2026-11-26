//! Pinned peer static keys (`SPEC-018-R5.3`).

use std::sync::Mutex;

use serde::{Deserialize, Serialize};

use crate::error::{RelayError, Result};

/// Largest device label in bytes.
pub const MAX_LABEL_BYTES: usize = 64;

/// A paired phone as seen by the desktop.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PinnedDevice {
    /// Phone static X25519 public key.
    pub public_key: [u8; 32],
    /// User-visible label sent by the phone during pairing.
    pub label: String,
    /// Pairing time, Unix epoch milliseconds.
    pub paired_at_ms: u64,
}

/// Storage of pinned peer keys. Production implementations persist through the OS Keychain.
pub trait PinStore: Send + Sync {
    /// `true` if `public_key` is pinned.
    ///
    /// # Errors
    ///
    /// Returns [`RelayError::Store`] or [`RelayError::Poisoned`] on storage failure.
    fn is_pinned(&self, public_key: &[u8; 32]) -> Result<bool>;

    /// Pins `device`, replacing any entry with the same key.
    ///
    /// # Errors
    ///
    /// Returns [`RelayError::Store`] or [`RelayError::Poisoned`] on storage failure.
    fn pin(&self, device: PinnedDevice) -> Result<()>;

    /// Removes the pin for `public_key`; returns whether one existed.
    ///
    /// # Errors
    ///
    /// Returns [`RelayError::Store`] or [`RelayError::Poisoned`] on storage failure.
    fn revoke(&self, public_key: &[u8; 32]) -> Result<bool>;

    /// All pinned devices.
    ///
    /// # Errors
    ///
    /// Returns [`RelayError::Store`] or [`RelayError::Poisoned`] on storage failure.
    fn list(&self) -> Result<Vec<PinnedDevice>>;
}

/// In-memory [`PinStore`] for tests and loopback harnesses.
#[derive(Debug, Default)]
pub struct MemoryPinStore {
    devices: Mutex<Vec<PinnedDevice>>,
}

impl PinStore for MemoryPinStore {
    fn is_pinned(&self, public_key: &[u8; 32]) -> Result<bool> {
        let guard = self.devices.lock().map_err(|_| RelayError::Poisoned)?;
        Ok(guard.iter().any(|d| d.public_key == *public_key))
    }

    fn pin(&self, device: PinnedDevice) -> Result<()> {
        let mut guard = self.devices.lock().map_err(|_| RelayError::Poisoned)?;
        guard.retain(|d| d.public_key != device.public_key);
        guard.push(device);
        Ok(())
    }

    fn revoke(&self, public_key: &[u8; 32]) -> Result<bool> {
        let mut guard = self.devices.lock().map_err(|_| RelayError::Poisoned)?;
        let before = guard.len();
        guard.retain(|d| d.public_key != *public_key);
        Ok(guard.len() != before)
    }

    fn list(&self) -> Result<Vec<PinnedDevice>> {
        Ok(self
            .devices
            .lock()
            .map_err(|_| RelayError::Poisoned)?
            .clone())
    }
}

/// Validates a device label: non-blank, ≤ [`MAX_LABEL_BYTES`], no control characters.
///
/// # Errors
///
/// Returns [`RelayError::Invalid`] (`label`).
pub fn validate_label(label: &str) -> Result<()> {
    if label.trim().is_empty()
        || label.len() > MAX_LABEL_BYTES
        || label.chars().any(char::is_control)
    {
        return Err(RelayError::Invalid("label"));
    }
    Ok(())
}
