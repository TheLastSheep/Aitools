//! Read one pasteboard generation for an explicit launcher paste.

use std::io::Cursor;

use base64::{engine::general_purpose::STANDARD, Engine};
use image::{ImageDecoder, ImageFormat, ImageReader, Limits};
use objc2_app_kit::{
    NSPasteboard, NSPasteboardTypeFileURL, NSPasteboardTypePNG, NSPasteboardTypeTIFF,
};
use objc2_foundation::{NSInteger, NSString};

use crate::context::CopiedFileEntry;
use crate::launcher_image::{validate_image_bytes, MAX_BYTES, MAX_PIXELS, MAX_SIDE};
use crate::macos_copied_files::read_entries;
use crate::{NativeError, Result};

const MAX_TIFF_BYTES: usize = 32 * 1024 * 1024;

/// Native selection gathered without reading clipboard text or opening a file.
pub enum NativePasteSelection {
    Files(Vec<CopiedFileEntry>),
    Image(String),
}

/// Reads native files or a single image during an explicit paste.
///
/// # Errors
/// Rejects malformed or over-budget images.
pub fn read_launcher_paste(allow_image: bool) -> Result<Option<NativePasteSelection>> {
    objc2::rc::autoreleasepool(|_| {
        let board = NSPasteboard::generalPasteboard();
        read_selection(&board, board.changeCount(), allow_image)
    })
}

fn read_selection(
    board: &NSPasteboard,
    generation: NSInteger,
    allow_image: bool,
) -> Result<Option<NativePasteSelection>> {
    let result = read_commit_candidate(board, generation, allow_image);
    if generation != board.changeCount() {
        return Ok(None);
    }
    result
}

fn read_commit_candidate(
    board: &NSPasteboard,
    generation: NSInteger,
    allow_image: bool,
) -> Result<Option<NativePasteSelection>> {
    if generation != board.changeCount() {
        return Ok(None);
    }
    let files = read_entries(board, generation);
    if !files.is_empty() {
        return Ok(Some(NativePasteSelection::Files(files)));
    }
    if !allow_image || generation != board.changeCount() {
        return Ok(None);
    }
    let Some(items) = board.pasteboardItems().filter(|items| items.len() == 1) else {
        return Ok(None);
    };
    let Some(item) = items.firstObject() else {
        return Ok(None);
    };
    // SAFETY: These are immutable, static AppKit pasteboard identifiers.
    let (file, png, tiff) = unsafe {
        (
            NSPasteboardTypeFileURL,
            NSPasteboardTypePNG,
            NSPasteboardTypeTIFF,
        )
    };
    if item.types().containsObject(file) {
        return Ok(None);
    }
    let jpeg = NSString::from_str("public.jpeg");
    for (ty, format) in [
        (png, ImageFormat::Png),
        (&*jpeg, ImageFormat::Jpeg),
        (tiff, ImageFormat::Tiff),
    ] {
        if generation != board.changeCount() {
            break;
        }
        if let Some(data) = item.dataForType(ty) {
            let limit = if format == ImageFormat::Tiff {
                MAX_TIFF_BYTES
            } else {
                MAX_BYTES
            };
            if data.len() > limit {
                return Err(invalid_image());
            }
            let image = image_data_url(&data.to_vec(), format)?;
            return Ok(Some(NativePasteSelection::Image(image)));
        }
    }
    Ok(None)
}

fn image_data_url(bytes: &[u8], format: ImageFormat) -> Result<String> {
    let converted;
    let (bytes, format) = if format == ImageFormat::Tiff {
        if bytes.len() > MAX_TIFF_BYTES || image::guess_format(bytes).ok() != Some(format) {
            return Err(invalid_image());
        }
        let mut reader = ImageReader::with_format(Cursor::new(bytes), format);
        let mut limits = Limits::default();
        limits.max_image_width = Some(MAX_SIDE);
        limits.max_image_height = Some(MAX_SIDE);
        limits.max_alloc = Some(96 * 1024 * 1024);
        reader.limits(limits);
        let decoder = reader.into_decoder().map_err(|_| invalid_image())?;
        let (w, h) = decoder.dimensions();
        if w == 0 || h == 0 || u64::from(w) * u64::from(h) > MAX_PIXELS {
            return Err(invalid_image());
        }
        let image = image::DynamicImage::from_decoder(decoder).map_err(|_| invalid_image())?;
        let mut out = Cursor::new(Vec::new());
        image
            .write_to(&mut out, ImageFormat::Png)
            .map_err(|_| invalid_image())?;
        converted = out.into_inner();
        (converted.as_slice(), ImageFormat::Png)
    } else {
        (bytes, format)
    };
    validate_image_bytes(bytes, format)?;
    Ok(format!(
        "data:{};base64,{}",
        format.to_mime_type(),
        STANDARD.encode(bytes)
    ))
}

fn invalid_image() -> NativeError {
    NativeError::Clipboard("Cannot paste this image within the launcher limits".into())
}

#[cfg(test)]
#[path = "macos_launcher_paste_tests.rs"]
mod tests;
