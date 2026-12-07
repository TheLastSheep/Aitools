//! Bounded clipboard-image validation for explicit launcher actions.

use std::io::Cursor;

use base64::{engine::general_purpose::STANDARD, Engine};
use image::{ImageFormat, ImageReader};

use crate::{NativeError, Result};

pub(crate) const MAX_BYTES: usize = 8 * 1024 * 1024;
pub(crate) const MAX_SIDE: u32 = 4096;
pub(crate) const MAX_PIXELS: u64 = 8_000_000;

/// Validates an image data URL without allocating a decoded pixel buffer.
///
/// # Errors
/// Returns a clipboard error for malformed, unsupported, or oversized data.
pub fn validate_pasted_image(data_url: &str) -> Result<()> {
    let invalid = || NativeError::Clipboard("Expected a valid PNG or JPEG image".into());
    let too_large = || NativeError::Clipboard("Image exceeds the launcher size limit".into());
    let (header, encoded) = data_url.split_once(',').ok_or_else(invalid)?;
    let format = match header {
        "data:image/png;base64" => ImageFormat::Png,
        "data:image/jpeg;base64" => ImageFormat::Jpeg,
        _ => return Err(invalid()),
    };
    if encoded.len() > MAX_BYTES.div_ceil(3) * 4 {
        return Err(too_large());
    }
    let bytes = STANDARD.decode(encoded).map_err(|_| invalid())?;
    validate_image_bytes(&bytes, format)
}

pub(crate) fn validate_image_bytes(bytes: &[u8], format: ImageFormat) -> Result<()> {
    let invalid = || NativeError::Clipboard("Expected a valid PNG or JPEG image".into());
    let too_large = || NativeError::Clipboard("Image exceeds the launcher size limit".into());
    if bytes.len() > MAX_BYTES {
        return Err(too_large());
    }
    if image::guess_format(bytes).ok() != Some(format) {
        return Err(invalid());
    }
    let (width, height) = ImageReader::with_format(Cursor::new(bytes), format)
        .into_dimensions()
        .map_err(|_| invalid())?;
    if width == 0
        || height == 0
        || width > MAX_SIDE
        || height > MAX_SIDE
        || u64::from(width) * u64::from(height) > MAX_PIXELS
    {
        return Err(too_large());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{validate_pasted_image, MAX_BYTES, MAX_PIXELS, MAX_SIDE, STANDARD};
    use base64::Engine;
    use image::{DynamicImage, ImageFormat};
    use std::io::Cursor;

    #[test]
    fn spec_017_r3c_preview_limits_match_host() {
        let preview =
            include_str!("../../../packages/renderer-svelte/src/lib/launcherImagePreview.ts");
        let image = include_str!("../../../packages/renderer-svelte/src/lib/launcherImage.ts");

        let preview_limits = preview.replace('_', "");
        assert!(preview_limits.contains(&format!("const MAXSIDE = {MAX_SIDE};")));
        assert!(preview_limits.contains(&format!("const MAXPIXELS = {MAX_PIXELS};")));
        assert!(image.contains(&format!(
            "const MAX_IMAGE_BYTES = {} * 1024 * 1024;",
            MAX_BYTES / (1024 * 1024)
        )));
    }

    #[test]
    fn spec_016_r2c_rejects_invalid_or_oversized_images() {
        fn png(width: u32, height: u32) -> String {
            let mut encoded = Cursor::new(Vec::new());
            DynamicImage::new_luma8(width, height)
                .write_to(&mut encoded, ImageFormat::Png)
                .unwrap();
            format!(
                "data:image/png;base64,{}",
                STANDARD.encode(encoded.into_inner())
            )
        }
        let valid = png(2, 2);
        assert!(validate_pasted_image(&valid).is_ok());
        assert!(validate_pasted_image(&valid.replace("png", "jpeg")).is_err());
        assert!(validate_pasted_image("data:image/png;base64,malformed").is_err());
        assert!(validate_pasted_image(&png(4097, 1)).is_err());
        assert!(validate_pasted_image(&png(4000, 2001)).is_err());
        assert!(validate_pasted_image(&format!(
            "data:image/png;base64,{}",
            "A".repeat(12 * 1024 * 1024)
        ))
        .is_err());
    }
}
