//! Single-use pairing QR (`SPEC-018-R5.2`).

use std::net::{IpAddr, SocketAddr};
use std::sync::Mutex;

use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine as _;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::error::{random_bytes, RelayError, Result};

/// Prefix of every pairing QR text.
pub const QR_PREFIX: &str = "aitools-relay:1:";
/// Largest accepted pairing QR text in bytes.
pub const MAX_QR_BYTES: usize = 512;
/// Pairing token lifetime in milliseconds.
pub const TOKEN_TTL_MS: u64 = 120_000;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Wire {
    v: u8,
    host: String,
    port: u16,
    pk: String,
    token: String,
}

/// Decoded pairing QR contents.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PairingPayload {
    /// Desktop listener IP literal.
    pub host: IpAddr,
    /// Desktop listener port (non-zero).
    pub port: u16,
    /// Desktop static X25519 public key.
    pub desktop_pk: [u8; 32],
    /// 128-bit single-use pairing token.
    pub token: [u8; 16],
}

fn decode_fixed<const N: usize>(text: &str, what: &'static str) -> Result<[u8; N]> {
    URL_SAFE_NO_PAD
        .decode(text)
        .ok()
        .and_then(|b| <[u8; N]>::try_from(b).ok())
        .ok_or(RelayError::InvalidPairing(what))
}

impl PairingPayload {
    /// Encodes the QR text `aitools-relay:1:<base64url JSON>`.
    ///
    /// # Errors
    ///
    /// Returns [`RelayError::InvalidPairing`] if the port is zero or the text would exceed
    /// [`MAX_QR_BYTES`].
    pub fn to_qr_text(&self) -> Result<String> {
        if self.port == 0 {
            return Err(RelayError::InvalidPairing("port"));
        }
        let wire = Wire {
            v: 1,
            host: self.host.to_string(),
            port: self.port,
            pk: URL_SAFE_NO_PAD.encode(self.desktop_pk),
            token: URL_SAFE_NO_PAD.encode(self.token),
        };
        let json = serde_json::to_vec(&wire).map_err(|_| RelayError::InvalidPairing("json"))?;
        let text = format!("{QR_PREFIX}{}", URL_SAFE_NO_PAD.encode(json));
        if text.len() > MAX_QR_BYTES {
            return Err(RelayError::InvalidPairing("too long"));
        }
        Ok(text)
    }

    /// Parses and validates scanned QR text.
    ///
    /// # Errors
    ///
    /// Returns [`RelayError::InvalidPairing`] for a wrong prefix or version, unknown fields, a
    /// non-IP host, port 0, wrong key/token lengths, or text over [`MAX_QR_BYTES`].
    pub fn parse(text: &str) -> Result<Self> {
        let text = text.trim();
        if text.len() > MAX_QR_BYTES {
            return Err(RelayError::InvalidPairing("too long"));
        }
        let body = text
            .strip_prefix(QR_PREFIX)
            .ok_or(RelayError::InvalidPairing("prefix"))?;
        let json = URL_SAFE_NO_PAD
            .decode(body)
            .map_err(|_| RelayError::InvalidPairing("encoding"))?;
        let wire: Wire =
            serde_json::from_slice(&json).map_err(|_| RelayError::InvalidPairing("json"))?;
        if wire.v != 1 {
            return Err(RelayError::InvalidPairing("version"));
        }
        if wire.port == 0 {
            return Err(RelayError::InvalidPairing("port"));
        }
        let host: IpAddr = wire
            .host
            .parse()
            .map_err(|_| RelayError::InvalidPairing("host"))?;
        Ok(Self {
            host,
            port: wire.port,
            desktop_pk: decode_fixed(&wire.pk, "pk")?,
            token: decode_fixed(&wire.token, "token")?,
        })
    }

    /// Socket address of the desktop listener.
    #[must_use]
    pub fn addr(&self) -> SocketAddr {
        SocketAddr::new(self.host, self.port)
    }
}

/// Noise PSK derived from a pairing token: `SHA-256("aitools-relay/pair/v1" ‖ token)`.
#[must_use]
pub fn pairing_psk(token: &[u8; 16]) -> [u8; 32] {
    let mut h = Sha256::new();
    h.update(b"aitools-relay/pair/v1");
    h.update(token);
    h.finalize().into()
}

#[derive(Clone, Copy)]
struct Active {
    token: [u8; 16],
    expires_at_ms: u64,
}

/// Desktop-side issuer of single-use pairing tokens. Issuing revokes the previous token.
#[derive(Default)]
pub struct PairingAuthority {
    active: Mutex<Option<Active>>,
}

impl PairingAuthority {
    /// Creates an authority with no active token.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Issues a fresh token valid for [`TOKEN_TTL_MS`] from `now_ms`.
    ///
    /// # Errors
    ///
    /// Returns [`RelayError::Random`] or [`RelayError::Poisoned`].
    pub fn issue(&self, now_ms: u64) -> Result<[u8; 16]> {
        let token = random_bytes::<16>()?;
        let mut guard = self.active.lock().map_err(|_| RelayError::Poisoned)?;
        *guard = Some(Active {
            token,
            expires_at_ms: now_ms.saturating_add(TOKEN_TTL_MS),
        });
        Ok(token)
    }

    /// Revokes any active token.
    ///
    /// # Errors
    ///
    /// Returns [`RelayError::Poisoned`] if the lock is poisoned.
    pub fn revoke(&self) -> Result<()> {
        *self.active.lock().map_err(|_| RelayError::Poisoned)? = None;
        Ok(())
    }

    /// The active, unexpired token (not consumed).
    pub(crate) fn current(&self, now_ms: u64) -> Result<[u8; 16]> {
        let guard = self.active.lock().map_err(|_| RelayError::Poisoned)?;
        match *guard {
            Some(a) if now_ms < a.expires_at_ms => Ok(a.token),
            _ => Err(RelayError::TokenExpired),
        }
    }

    /// Consumes `token` if it is still the active, unexpired one.
    pub(crate) fn consume(&self, token: &[u8; 16], now_ms: u64) -> Result<()> {
        let mut guard = self.active.lock().map_err(|_| RelayError::Poisoned)?;
        match *guard {
            Some(a) if a.token == *token && now_ms < a.expires_at_ms => {
                *guard = None;
                Ok(())
            }
            _ => Err(RelayError::TokenExpired),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> PairingPayload {
        PairingPayload {
            host: "192.168.1.20".parse().unwrap_or(IpAddr::from([0, 0, 0, 0])),
            port: 47_321,
            desktop_pk: [7; 32],
            token: [9; 16],
        }
    }

    fn wire_text(json: &str) -> String {
        format!("{QR_PREFIX}{}", URL_SAFE_NO_PAD.encode(json))
    }

    #[test]
    fn spec_018_r5_qr_round_trips_and_rejects_bad_input() -> Result<()> {
        let qr = sample().to_qr_text()?;
        assert!(qr.len() <= MAX_QR_BYTES);
        assert_eq!(PairingPayload::parse(&qr)?, sample());
        let pk = URL_SAFE_NO_PAD.encode([7_u8; 32]);
        let tok = URL_SAFE_NO_PAD.encode([9_u8; 16]);
        let bad = [
            qr.replacen("aitools-relay:1:", "aitools-relay:2:", 1),
            wire_text(&format!(
                r#"{{"v":2,"host":"10.0.0.1","port":1,"pk":"{pk}","token":"{tok}"}}"#
            )),
            wire_text(&format!(
                r#"{{"v":1,"host":"desk.local","port":1,"pk":"{pk}","token":"{tok}"}}"#
            )),
            wire_text(&format!(
                r#"{{"v":1,"host":"10.0.0.1","port":0,"pk":"{pk}","token":"{tok}"}}"#
            )),
            wire_text(&format!(
                r#"{{"v":1,"host":"10.0.0.1","port":1,"pk":"{tok}","token":"{tok}"}}"#
            )),
            wire_text(&format!(
                r#"{{"v":1,"host":"10.0.0.1","port":1,"pk":"{pk}","token":"{pk}"}}"#
            )),
            wire_text(&format!(
                r#"{{"v":1,"host":"10.0.0.1","port":1,"pk":"{pk}","token":"{tok}","x":1}}"#
            )),
            format!("{QR_PREFIX}{}", "A".repeat(MAX_QR_BYTES)),
        ];
        for text in bad {
            assert!(PairingPayload::parse(&text).is_err(), "{text}");
        }
        Ok(())
    }

    #[test]
    fn spec_018_r5_token_is_single_use_expires_and_is_revoked_by_reissue() -> Result<()> {
        let auth = PairingAuthority::new();
        assert!(auth.current(0).is_err());
        let t1 = auth.issue(1_000)?;
        assert_eq!(auth.current(1_000 + TOKEN_TTL_MS - 1)?, t1);
        assert!(auth.current(1_000 + TOKEN_TTL_MS).is_err());
        let t2 = auth.issue(5_000)?;
        assert!(
            auth.consume(&t1, 5_001).is_err(),
            "reissue revokes the old token"
        );
        auth.consume(&t2, 5_001)?;
        assert!(auth.consume(&t2, 5_002).is_err(), "single use");
        assert_ne!(pairing_psk(&t1), pairing_psk(&t2));
        Ok(())
    }
}
