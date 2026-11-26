//! Relay messages and payload validation (`SPEC-018-R5.4`, `R5.5`, `SPEC-018-R11`).

use base64::engine::general_purpose::STANDARD;
use base64::Engine as _;
use serde::{Deserialize, Serialize};

use crate::error::{random_bytes, RelayError, Result};
use crate::image_meta::{has_metadata, magic_matches};

/// Largest item / clip id in bytes.
pub const MAX_ID_BYTES: usize = 64;
/// Largest relayed text (UTF-8 bytes).
pub const MAX_TEXT_BYTES: usize = 64 * 1024;
/// Largest decoded relayed image in bytes.
pub const MAX_IMAGE_BYTES: usize = 10 * 1024 * 1024;
/// Largest number of clip entries in one `clips` message.
pub const MAX_CLIP_BATCH: usize = 200;

const MOBILE_TOOL_PREFIX: &str = "app.tbox.";
const MAX_MOBILE_SLUG_BYTES: usize = 64;

/// Kind of relayed item.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ItemKind {
    /// Free text (OCR, tool output).
    Text,
    /// An `http`/`https` URL.
    Url,
    /// A scanned code result.
    Scan,
    /// A JPEG/PNG image.
    Image,
}

/// Accepted image formats.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ImageMime {
    /// `image/jpeg`
    #[serde(rename = "image/jpeg")]
    Jpeg,
    /// `image/png`
    #[serde(rename = "image/png")]
    Png,
}

impl ImageMime {
    /// File extension without a dot.
    #[must_use]
    pub fn extension(self) -> &'static str {
        match self {
            Self::Jpeg => "jpg",
            Self::Png => "png",
        }
    }
}

/// Base64 (standard, padded) image body.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RelayImage {
    /// Declared format; must match the magic bytes.
    pub mime: ImageMime,
    /// Standard Base64 of the image bytes.
    pub data: String,
}

/// One phone→desktop item (`SPEC-018-R5.5`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RelayItem {
    /// 1..=64 bytes of `[A-Za-z0-9_-]`.
    pub id: String,
    /// Item kind.
    pub kind: ItemKind,
    /// Text body for `text` / `url` / `scan`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    /// Image body for `image`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image: Option<RelayImage>,
    /// Sending TBox tool id (`app.tbox.*`).
    pub source_tool: String,
    /// Capture time, Unix epoch milliseconds.
    pub captured_at_ms: u64,
}

/// A validated, decoded item body.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ValidatedPayload {
    /// `text` / `url` / `scan` body.
    Text {
        /// Original kind.
        kind: ItemKind,
        /// Text body.
        text: String,
    },
    /// Decoded image bytes.
    Image {
        /// Format.
        mime: ImageMime,
        /// Raw bytes (magic checked, no EXIF/XMP).
        bytes: Vec<u8>,
    },
}

impl RelayItem {
    /// Builds a text-like item (`text`, `url` or `scan`).
    #[must_use]
    pub fn text(id: String, kind: ItemKind, text: String, source_tool: String, at_ms: u64) -> Self {
        Self {
            id,
            kind,
            text: Some(text),
            image: None,
            source_tool,
            captured_at_ms: at_ms,
        }
    }

    /// Builds an image item from raw bytes.
    #[must_use]
    pub fn image(
        id: String,
        mime: ImageMime,
        bytes: &[u8],
        source_tool: String,
        at_ms: u64,
    ) -> Self {
        Self {
            id,
            kind: ItemKind::Image,
            text: None,
            image: Some(RelayImage {
                mime,
                data: STANDARD.encode(bytes),
            }),
            source_tool,
            captured_at_ms: at_ms,
        }
    }

    /// Validates the item and decodes its body.
    ///
    /// # Errors
    ///
    /// Returns [`RelayError::Invalid`] with one of `id`, `source_tool`, `text_missing`,
    /// `text_too_long`, `unexpected_image`, `url_scheme`, `image_missing`, `unexpected_text`,
    /// `image_encoding`, `image_too_large`, `image_mime_mismatch`, `image_metadata`.
    pub fn validate(&self) -> Result<ValidatedPayload> {
        if !valid_id(&self.id) {
            return Err(RelayError::Invalid("id"));
        }
        validate_mobile_tool_id(&self.source_tool)?;
        match self.kind {
            ItemKind::Text | ItemKind::Url | ItemKind::Scan => {
                if self.image.is_some() {
                    return Err(RelayError::Invalid("unexpected_image"));
                }
                let text = self.text.as_deref().unwrap_or_default();
                validate_text(text)?;
                if self.kind == ItemKind::Url && !is_http_url(text) {
                    return Err(RelayError::Invalid("url_scheme"));
                }
                Ok(ValidatedPayload::Text {
                    kind: self.kind,
                    text: text.to_owned(),
                })
            }
            ItemKind::Image => {
                if self.text.is_some() {
                    return Err(RelayError::Invalid("unexpected_text"));
                }
                let image = self
                    .image
                    .as_ref()
                    .ok_or(RelayError::Invalid("image_missing"))?;
                if image.data.len() > MAX_IMAGE_BYTES.div_ceil(3) * 4 {
                    return Err(RelayError::Invalid("image_too_large"));
                }
                let bytes = STANDARD
                    .decode(&image.data)
                    .map_err(|_| RelayError::Invalid("image_encoding"))?;
                if bytes.is_empty() || bytes.len() > MAX_IMAGE_BYTES {
                    return Err(RelayError::Invalid("image_too_large"));
                }
                if !magic_matches(image.mime, &bytes) {
                    return Err(RelayError::Invalid("image_mime_mismatch"));
                }
                if has_metadata(image.mime, &bytes) {
                    return Err(RelayError::Invalid("image_metadata"));
                }
                Ok(ValidatedPayload::Image {
                    mime: image.mime,
                    bytes,
                })
            }
        }
    }
}

/// Where a clipboard-history entry was first captured.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ClipOrigin {
    /// Captured on desktop.
    Desktop,
    /// Captured on the phone.
    Mobile,
}

/// One clipboard-history entry (`SPEC-018-R11`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ClipEntry {
    /// 1..=64 bytes of `[A-Za-z0-9_-]`.
    pub id: String,
    /// 1..=64 KiB UTF-8 text.
    pub text: String,
    /// Capturing device.
    pub origin: ClipOrigin,
    /// Capture time, Unix epoch milliseconds.
    pub captured_at_ms: u64,
}

impl ClipEntry {
    /// Validates id and text.
    ///
    /// # Errors
    ///
    /// Returns [`RelayError::Invalid`] (`id`, `text_missing`, `text_too_long`).
    pub fn validate(&self) -> Result<()> {
        if !valid_id(&self.id) {
            return Err(RelayError::Invalid("id"));
        }
        validate_text(&self.text)
    }
}

/// Validates a `clips` batch: size, each entry, and that every entry has `origin`.
///
/// # Errors
///
/// Returns [`RelayError::Invalid`] (`clip_batch`, `clip_origin`, or an entry error).
pub fn validate_clip_batch(entries: &[ClipEntry], origin: ClipOrigin) -> Result<()> {
    if entries.len() > MAX_CLIP_BATCH {
        return Err(RelayError::Invalid("clip_batch"));
    }
    for entry in entries {
        entry.validate()?;
        if entry.origin != origin {
            return Err(RelayError::Invalid("clip_origin"));
        }
    }
    Ok(())
}

/// Application messages carried inside a Noise session (`SPEC-018-R5.4`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum RelayMessage {
    /// Phone → desktop item.
    Item(RelayItem),
    /// Clipboard-history batch (phone sends mobile-origin, desktop replies desktop-origin).
    Clips {
        /// Entries, at most [`MAX_CLIP_BATCH`].
        entries: Vec<ClipEntry>,
    },
    /// Positive reply for `id`.
    Ack {
        /// Acknowledged id.
        id: String,
    },
    /// Negative reply for `id` with a machine-readable reason.
    Reject {
        /// Rejected id (empty when unknown).
        id: String,
        /// Reason code.
        reason: String,
    },
}

/// Validates an `app.tbox.<slug>` tool id with the `SPEC-003-R4` slug rules.
///
/// # Errors
///
/// Returns [`RelayError::Invalid`] (`source_tool`).
pub fn validate_mobile_tool_id(id: &str) -> Result<()> {
    let ok = id.strip_prefix(MOBILE_TOOL_PREFIX).is_some_and(|slug| {
        !slug.is_empty()
            && slug.len() <= MAX_MOBILE_SLUG_BYTES
            && slug.split('-').all(|seg| {
                !seg.is_empty()
                    && seg
                        .bytes()
                        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
            })
    });
    if ok {
        Ok(())
    } else {
        Err(RelayError::Invalid("source_tool"))
    }
}

/// A fresh 32-hex-character random id (item ids, trace ids).
///
/// # Errors
///
/// Returns [`RelayError::Random`] if the OS random source fails.
pub fn fresh_id() -> Result<String> {
    Ok(random_bytes::<16>()?
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect())
}

fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= MAX_ID_BYTES
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

fn validate_text(text: &str) -> Result<()> {
    if text.trim().is_empty() {
        return Err(RelayError::Invalid("text_missing"));
    }
    if text.len() > MAX_TEXT_BYTES {
        return Err(RelayError::Invalid("text_too_long"));
    }
    Ok(())
}

fn is_http_url(text: &str) -> bool {
    let lower = text.trim().to_ascii_lowercase();
    ["http://", "https://"]
        .iter()
        .any(|p| lower.len() > p.len() && lower.starts_with(p))
}

#[cfg(test)]
mod tests;
