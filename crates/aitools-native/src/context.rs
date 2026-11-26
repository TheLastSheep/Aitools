//! Clipboard helpers and public pre-focus context API (`SPEC-001-R1`, `SPEC-007-R2`, `SPEC-016-R3`).

use std::borrow::Cow;
use std::io::Cursor;
use std::path::Path;
use std::sync::Mutex;

use base64::{engine::general_purpose::STANDARD as BASE64_STANDARD, Engine as _};
use image::{DynamicImage, ImageFormat, RgbaImage};
use serde::{Deserialize, Serialize};

pub use crate::live_context::{
    capture_frontmost_snapshot, capture_live_pre_focus_context, capture_pre_focus_context,
    ActiveWindowSnapshot, ContextChip, ContextChipKind, LivePreFocusContext, PreFocusContext,
};
pub use crate::wake_selection::{capture_wake_selection, WakeSelectionError};
use crate::{NativeError, Result};

/// File or directory metadata read from the system pasteboard (`SPEC-015-R6`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CopiedFileEntry {
    /// Absolute filesystem path of the copied item.
    pub path: String,
    /// Basename of the file or directory.
    pub name: String,
    /// `true` when the target exists as a regular file.
    pub is_file: bool,
    /// `true` when the target exists as a directory.
    pub is_directory: bool,
}

/// Abstraction over OS clipboard so CI tests do not mutate the host pasteboard.
pub trait ClipboardProvider: Send + Sync {
    /// Reads plain UTF-8 text from the clipboard, returning `None` if empty or non-text.
    ///
    /// # Errors
    ///
    /// Returns [`NativeError::Clipboard`] if accessing the system pasteboard fails.
    fn get_text(&self) -> Result<Option<String>>;

    /// Writes `text` to the clipboard.
    ///
    /// # Errors
    ///
    /// Returns [`NativeError::Clipboard`] if writing to the system pasteboard fails.
    fn set_text(&self, text: &str) -> Result<()>;

    /// Reads the current clipboard image encoded as a PNG `data:image/png;base64,...` URI.
    ///
    /// # Errors
    ///
    /// Returns [`NativeError::Clipboard`] if reading or encoding the image fails.
    fn get_image_data_url(&self) -> Result<Option<String>> {
        Ok(None)
    }

    /// Writes an image from a `data:` URI, local file path, or raw base64 string to the clipboard.
    ///
    /// # Errors
    ///
    /// Returns [`NativeError::Clipboard`] if decoding the image or writing to the pasteboard fails.
    fn set_image_from_input(&self, input: &str) -> Result<()> {
        let _ = input;
        Err(NativeError::Clipboard(
            "image clipboard writes are not supported by this provider".into(),
        ))
    }

    /// Reads copied file entries from the OS pasteboard.
    ///
    /// # Errors
    ///
    /// Returns [`NativeError::Clipboard`] if querying the file pasteboard fails.
    fn get_copied_files(&self) -> Result<Vec<CopiedFileEntry>> {
        Ok(Vec::new())
    }

    /// Writes file paths to the OS pasteboard.
    ///
    /// # Errors
    ///
    /// Returns [`NativeError::Clipboard`] if any path is invalid or writing fails.
    fn set_copied_files(&self, paths: &[String]) -> Result<()> {
        let _ = paths;
        Err(NativeError::Clipboard(
            "file clipboard writes are not supported by this provider".into(),
        ))
    }
}

/// System clipboard backed by `arboard` and native OS pasteboard APIs.
pub struct SystemClipboard;

impl ClipboardProvider for SystemClipboard {
    fn get_text(&self) -> Result<Option<String>> {
        let mut board = arboard::Clipboard::new()
            .map_err(|e| NativeError::Clipboard(format!("clipboard init: {e}")))?;
        match board.get_text() {
            Ok(txt) if !txt.is_empty() => Ok(Some(txt)),
            Ok(_) => Ok(None),
            Err(arboard::Error::ContentNotAvailable) => Ok(None),
            Err(e) => Err(NativeError::Clipboard(format!("clipboard read: {e}"))),
        }
    }

    fn set_text(&self, text: &str) -> Result<()> {
        let mut board = arboard::Clipboard::new()
            .map_err(|e| NativeError::Clipboard(format!("clipboard init: {e}")))?;
        board
            .set_text(text.to_string())
            .map_err(|e| NativeError::Clipboard(format!("clipboard write: {e}")))
    }

    fn get_image_data_url(&self) -> Result<Option<String>> {
        let mut board = arboard::Clipboard::new()
            .map_err(|e| NativeError::Clipboard(format!("clipboard init: {e}")))?;
        match board.get_image() {
            Ok(img) => encode_rgba_to_png_data_url(img.width, img.height, &img.bytes).map(Some),
            Err(arboard::Error::ContentNotAvailable) => Ok(None),
            Err(e) => Err(NativeError::Clipboard(format!("clipboard image read: {e}"))),
        }
    }

    fn set_image_from_input(&self, input: &str) -> Result<()> {
        let (width, height, rgba) = decode_image_input_rgba(input)?;
        let mut board = arboard::Clipboard::new()
            .map_err(|e| NativeError::Clipboard(format!("clipboard init: {e}")))?;
        board
            .set_image(arboard::ImageData {
                width,
                height,
                bytes: Cow::Borrowed(&rgba),
            })
            .map_err(|e| NativeError::Clipboard(format!("clipboard image write: {e}")))
    }

    fn get_copied_files(&self) -> Result<Vec<CopiedFileEntry>> {
        macos_get_copied_files()
    }

    fn set_copied_files(&self, paths: &[String]) -> Result<()> {
        macos_set_copied_files(paths)
    }
}

/// Deterministic in-memory clipboard for headless tests.
#[derive(Default)]
pub struct MemoryClipboard {
    text: Mutex<Option<String>>,
    image_data_url: Mutex<Option<String>>,
    files: Mutex<Vec<CopiedFileEntry>>,
}

impl MemoryClipboard {
    /// Creates an in-memory clipboard seeded with `text`.
    pub fn with_text(text: impl Into<String>) -> Self {
        Self {
            text: Mutex::new(Some(text.into())),
            image_data_url: Mutex::new(None),
            files: Mutex::new(Vec::new()),
        }
    }
}

impl ClipboardProvider for MemoryClipboard {
    fn get_text(&self) -> Result<Option<String>> {
        Ok(self
            .text
            .lock()
            .expect("memory clipboard mutex poisoned")
            .clone())
    }

    fn set_text(&self, text: &str) -> Result<()> {
        *self.text.lock().expect("memory clipboard mutex poisoned") = Some(text.to_string());
        Ok(())
    }

    fn get_image_data_url(&self) -> Result<Option<String>> {
        Ok(self
            .image_data_url
            .lock()
            .expect("memory clipboard image mutex poisoned")
            .clone())
    }

    fn set_image_from_input(&self, input: &str) -> Result<()> {
        let (width, height, rgba) = decode_image_input_rgba(input)?;
        let png_url = encode_rgba_to_png_data_url(width, height, &rgba)?;
        *self
            .image_data_url
            .lock()
            .expect("memory clipboard image mutex poisoned") = Some(png_url);
        Ok(())
    }

    fn get_copied_files(&self) -> Result<Vec<CopiedFileEntry>> {
        Ok(self
            .files
            .lock()
            .expect("memory clipboard files mutex poisoned")
            .clone())
    }

    fn set_copied_files(&self, paths: &[String]) -> Result<()> {
        let entries = paths
            .iter()
            .filter(|p| !p.trim().is_empty())
            .map(|raw| build_copied_file_entry(raw))
            .collect();
        *self
            .files
            .lock()
            .expect("memory clipboard files mutex poisoned") = entries;
        Ok(())
    }
}

/// Decodes a `data:` URI, image file path, or raw base64 payload into `(width, height, rgba8)` pixels.
///
/// # Errors
///
/// Returns [`NativeError::Clipboard`] if the input is empty or cannot be decoded as a supported image.
pub fn decode_image_input_rgba(input: &str) -> Result<(usize, usize, Vec<u8>)> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Err(NativeError::Clipboard(
            "image input must not be empty".into(),
        ));
    }

    let raw_bytes = if let Some(rest) = trimmed.strip_prefix("data:") {
        let (_, b64) = rest
            .split_once(";base64,")
            .ok_or_else(|| NativeError::Clipboard("data URL must be base64-encoded".into()))?;
        BASE64_STANDARD
            .decode(b64.trim())
            .map_err(|e| NativeError::Clipboard(format!("invalid base64 image data: {e}")))?
    } else if Path::new(trimmed).is_file() {
        std::fs::read(trimmed)
            .map_err(|e| NativeError::Clipboard(format!("failed to read image '{trimmed}': {e}")))?
    } else {
        BASE64_STANDARD
            .decode(trimmed)
            .map_err(|e| NativeError::Clipboard(format!("invalid image path or base64: {e}")))?
    };

    let dyn_img: DynamicImage = image::load_from_memory(&raw_bytes)
        .map_err(|e| NativeError::Clipboard(format!("unsupported image format: {e}")))?;
    let rgba = dyn_img.to_rgba8();
    Ok((
        rgba.width() as usize,
        rgba.height() as usize,
        rgba.into_raw(),
    ))
}

/// Encodes raw RGBA8 pixels into a `data:image/png;base64,...` URI.
///
/// # Errors
///
/// Returns [`NativeError::Clipboard`] if dimensions do not match `bytes.len()` or PNG encoding fails.
pub fn encode_rgba_to_png_data_url(width: usize, height: usize, bytes: &[u8]) -> Result<String> {
    let w = u32::try_from(width)
        .map_err(|_| NativeError::Clipboard("image width exceeds u32".into()))?;
    let h = u32::try_from(height)
        .map_err(|_| NativeError::Clipboard("image height exceeds u32".into()))?;
    let img = RgbaImage::from_raw(w, h, bytes.to_vec())
        .ok_or_else(|| NativeError::Clipboard("invalid RGBA image buffer dimensions".into()))?;
    let mut out = Cursor::new(Vec::new());
    DynamicImage::ImageRgba8(img)
        .write_to(&mut out, ImageFormat::Png)
        .map_err(|e| NativeError::Clipboard(format!("PNG encode failed: {e}")))?;
    Ok(format!(
        "data:image/png;base64,{}",
        BASE64_STANDARD.encode(out.into_inner())
    ))
}

pub(crate) fn build_copied_file_entry(raw: &str) -> CopiedFileEntry {
    let path = Path::new(raw);
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or(raw)
        .to_string();
    let meta = std::fs::metadata(path).ok();
    let is_directory = meta.as_ref().is_some_and(|m| m.is_dir());
    let is_file = meta.as_ref().is_some_and(|m| m.is_file());
    CopiedFileEntry {
        path: raw.to_string(),
        name,
        is_file,
        is_directory,
    }
}

#[cfg(target_os = "macos")]
fn macos_get_copied_files() -> Result<Vec<CopiedFileEntry>> {
    Ok(crate::macos_copied_files::read_general())
}

#[cfg(not(target_os = "macos"))]
fn macos_get_copied_files() -> Result<Vec<CopiedFileEntry>> {
    Ok(Vec::new())
}

#[cfg(target_os = "macos")]
fn macos_set_copied_files(paths: &[String]) -> Result<()> {
    use objc2::rc::Retained;
    use objc2::runtime::ProtocolObject;
    use objc2_app_kit::{
        NSPasteboard, NSPasteboardItem, NSPasteboardTypeFileURL, NSPasteboardWriting,
    };
    use objc2_foundation::{NSArray, NSString, NSURL};

    if paths.is_empty() {
        return Err(NativeError::Clipboard(
            "at least one file path is required".into(),
        ));
    }

    let mut ok = false;
    objc2::rc::autoreleasepool(|_| {
        let mut items: Vec<Retained<ProtocolObject<dyn NSPasteboardWriting>>> =
            Vec::with_capacity(paths.len());
        // SAFETY: `NSPasteboardTypeFileURL` is a static AppKit constant.
        let file_url_type = unsafe { NSPasteboardTypeFileURL };
        for raw in paths {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                continue;
            }
            let ns_path = NSString::from_str(trimmed);
            let url = NSURL::fileURLWithPath(&ns_path);
            let Some(url_abs) = url.absoluteString() else {
                continue;
            };
            let item = NSPasteboardItem::new();
            item.setString_forType(&url_abs, file_url_type);
            items.push(ProtocolObject::from_retained(item));
        }
        if items.is_empty() {
            return;
        }
        let pb = NSPasteboard::generalPasteboard();
        pb.clearContents();
        let arr = NSArray::from_retained_slice(&items);
        ok = pb.writeObjects(&arr);
    });

    if ok {
        Ok(())
    } else {
        Err(NativeError::Clipboard(
            "failed to write file URLs to NSPasteboard".into(),
        ))
    }
}

#[cfg(not(target_os = "macos"))]
fn macos_set_copied_files(_paths: &[String]) -> Result<()> {
    Err(NativeError::Clipboard(
        "file pasteboard writes are currently supported on macOS only".into(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spec_001_r1_captures_pre_focus_context_and_chips() {
        let board = MemoryClipboard::with_text("copied snippet");
        let ctx = capture_pre_focus_context(
            "wake-1",
            &board,
            Some("selected text".into()),
            Some("Finder".into()),
            Some("/Users/demo".into()),
        );
        let chips = ctx.to_chips();
        assert_eq!(chips.len(), 4);
        assert_eq!(chips[0].kind, ContextChipKind::Selection);
        assert_eq!(chips[1].value, "copied snippet");
        assert_eq!(chips[2].value, "Finder");
        assert_eq!(chips[3].value, "/Users/demo");
    }

    #[test]
    fn spec_016_r3_live_context_and_clipboard_media_helpers() {
        let board = MemoryClipboard::with_text("hello clip");
        let live = capture_live_pre_focus_context("wake-42", &board);
        assert_eq!(live.trace_id, "wake-42");
        assert_eq!(live.clipboard_preview.as_deref(), Some("hello clip"));
        assert!(live.captured_at_ms > 0);

        // 1x1 red PNG pixel roundtrip through MemoryClipboard image helper
        let png_data_url = encode_rgba_to_png_data_url(1, 1, &[255, 0, 0, 255]).unwrap();
        assert!(png_data_url.starts_with("data:image/png;base64,"));
        board.set_image_from_input(&png_data_url).unwrap();
        let read_back = board.get_image_data_url().unwrap().unwrap();
        assert!(read_back.starts_with("data:image/png;base64,"));

        // File clipboard roundtrip
        let tmp = tempfile::NamedTempFile::new().unwrap();
        let tmp_path = tmp.path().to_string_lossy().into_owned();
        board
            .set_copied_files(std::slice::from_ref(&tmp_path))
            .unwrap();
        let files = board.get_copied_files().unwrap();
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].path, tmp_path);
        assert!(files[0].is_file);
    }
}
