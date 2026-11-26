//! Relay error type.

use std::net::IpAddr;

use thiserror::Error;

/// Errors returned by pairing, handshakes, framing and payload validation.
#[derive(Debug, Error)]
pub enum RelayError {
    /// The listener address is not loopback or private LAN (`SPEC-018-R5.1`).
    #[error("bind address {0} is not loopback or private LAN")]
    BindNotPrivate(IpAddr),
    /// The pairing QR text is malformed (`SPEC-018-R5.2`).
    #[error("invalid pairing QR: {0}")]
    InvalidPairing(&'static str),
    /// No pairing token is active, it expired, or it was already consumed.
    #[error("pairing token missing, expired or already used")]
    TokenExpired,
    /// The desktop presented a static key different from the scanned QR.
    #[error("desktop static key does not match the pairing QR")]
    DesktopKeyMismatch,
    /// The initiator's static key is not pinned on this desktop.
    #[error("peer static key is not paired")]
    Unpaired,
    /// The first byte of the connection is not a known handshake mode.
    #[error("unknown handshake mode {0}")]
    UnknownMode(u8),
    /// The Noise handshake failed (wrong PSK, corrupted message, bad key).
    #[error("noise handshake failure: {0}")]
    Noise(String),
    /// Transport decryption failed (tampered, replayed or reordered frame).
    #[error("transport frame failed authentication")]
    Aead,
    /// A message exceeds the size limit; the session must be closed.
    #[error("message too large: {0} bytes")]
    Oversized(usize),
    /// A decrypted message is not a valid protocol message; it is dropped.
    #[error("malformed message: {0}")]
    Malformed(String),
    /// A structurally valid payload violates `SPEC-018-R5.5` / `R11`; the code is user-facing.
    #[error("invalid payload: {0}")]
    Invalid(&'static str),
    /// The peer answered with an explicit `reject` carrying this reason.
    #[error("rejected by peer: {0}")]
    Rejected(String),
    /// The peer closed the connection mid-message or before replying.
    #[error("connection closed")]
    Closed,
    /// The pin store (OS Keychain / Keystore backed) failed.
    #[error("pin store failure: {0}")]
    Store(String),
    /// Socket failure.
    #[error("i/o failure: {0}")]
    Io(#[from] std::io::Error),
    /// An internal lock was poisoned by a panicking thread.
    #[error("internal lock poisoned")]
    Poisoned,
    /// The OS random source failed.
    #[error("random source failure")]
    Random,
}

impl RelayError {
    /// Short machine-readable reason used in `reject` replies and counters.
    #[must_use]
    pub fn reason(&self) -> &'static str {
        match self {
            Self::BindNotPrivate(_) => "bind_not_private",
            Self::InvalidPairing(_) => "invalid_pairing",
            Self::TokenExpired => "token_expired",
            Self::DesktopKeyMismatch => "desktop_key_mismatch",
            Self::Unpaired => "unpaired",
            Self::UnknownMode(_) => "unknown_mode",
            Self::Noise(_) => "handshake",
            Self::Aead => "aead",
            Self::Oversized(_) => "oversized",
            Self::Malformed(_) => "malformed",
            Self::Invalid(code) => code,
            Self::Rejected(_) => "rejected",
            Self::Closed => "closed",
            Self::Store(_) => "store",
            Self::Io(_) => "io",
            Self::Poisoned => "poisoned",
            Self::Random => "random",
        }
    }
}

/// Relay result alias.
pub type Result<T> = std::result::Result<T, RelayError>;

pub(crate) fn noise(e: snow::Error) -> RelayError {
    RelayError::Noise(e.to_string())
}

pub(crate) fn random_bytes<const N: usize>() -> Result<[u8; N]> {
    let mut out = [0_u8; N];
    getrandom::fill(&mut out).map_err(|_| RelayError::Random)?;
    Ok(out)
}
