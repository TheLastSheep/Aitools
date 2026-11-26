//! `aitools-relay` — LAN pairing and phone→desktop relay protocol (`SPEC-018-R5`, `SPEC-018-R11`).
//!
//! One codec shared by the desktop receiver and the TBox sender:
//! - [`bind_private`] refuses non-private listener addresses (`R5.1`).
//! - [`PairingPayload`] / [`PairingAuthority`] implement the single-use pairing QR (`R5.2`).
//! - [`pair_as_phone`], [`reconnect_as_phone`] and [`accept`] run the Noise `XXpsk3` / `IK`
//!   handshakes and return an encrypted [`RelaySession`] (`R5.3`, `R5.4`).
//! - [`RelayItem`] / [`ClipEntry`] are the validated payloads (`R5.5`, `R11`).
//! - [`serve_session`] is the desktop receive loop; [`send_item`] and [`sync_clips`] are the
//!   phone side.
//!
//! The crate performs no key persistence: callers store [`StaticKeypair::to_secret`] in the OS
//! Keychain / Keystore (`INV-SEC-03`) and implement [`PinStore`] on top of it.

#![forbid(unsafe_code)]
#![warn(missing_docs)]

mod bind;
mod client;
mod clip;
mod counters;
mod error;
mod framing;
mod handshake;
mod image_meta;
mod keys;
mod message;
mod pairing;
mod pins;
mod sensitive;
mod serve;
mod session;

pub use bind::{bind_private, is_private_bind};
pub use client::{send_item, sync_clips};
pub use clip::{ClipHistory, DEFAULT_CLIP_CAPACITY};
pub use counters::{ActivityKind, DropReason, RelayCounters};
pub use error::{RelayError, Result};
pub use handshake::{accept, pair_as_phone, reconnect_as_phone, AcceptContext, Accepted};
pub use keys::StaticKeypair;
pub use message::{
    fresh_id, validate_clip_batch, validate_mobile_tool_id, ClipEntry, ClipOrigin, ImageMime,
    ItemKind, RelayImage, RelayItem, RelayMessage, ValidatedPayload, MAX_CLIP_BATCH, MAX_ID_BYTES,
    MAX_IMAGE_BYTES, MAX_TEXT_BYTES,
};
pub use pairing::{
    pairing_psk, PairingAuthority, PairingPayload, MAX_QR_BYTES, QR_PREFIX, TOKEN_TTL_MS,
};
pub use pins::{validate_label, MemoryPinStore, PinStore, PinnedDevice, MAX_LABEL_BYTES};
pub use sensitive::looks_sensitive;
pub use serve::{serve_session, RelayHandler};
pub use session::{RelaySession, MAX_MESSAGE_BYTES, MAX_PLAINTEXT_CHUNK};
