//! Pure-Rust monochrome icon analyzer matching ZTools `imageAnalysis.ts` (`SPEC-016-R2`).

use std::collections::HashMap;
use std::path::Path;

use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use base64::Engine as _;
use serde::{Deserialize, Serialize};

const TARGET_SAMPLES: usize = 1600;
const ALPHA_THRESHOLD: u8 = 20;
const COLOR_DISTANCE_THRESHOLD: f64 = 30.0;
const MIN_SIMILARITY_RATIO: f64 = 0.85;
const MIN_TRANSPARENCY_RATIO: f64 = 0.10;
const MIN_OPAQUE_PIXELS: usize = 20;
const MAX_ICON_FILE_BYTES: u64 = 16 * 1024 * 1024;
const MAX_DATA_URL_BASE64_BYTES: usize = 22 * 1024 * 1024;

/// Result of ZTools-parity monochrome icon color analysis (`SPEC-016-R2`).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[non_exhaustive]
pub struct IconAdaptation {
    /// Whether the icon is a pure-color silhouette over a transparent background.
    pub is_simple_icon: bool,
    /// Dominant hex RGB color (`"#rrggbb"`) when [`Self::is_simple_icon`] is `true`.
    pub main_color: Option<String>,
    /// Whether the dominant color has W3C perceived luminance `< 0.5`.
    pub is_dark: bool,
    /// Whether the UI should invert this icon when rendered on a matching dark/light background.
    pub needs_adaptation: bool,
}

impl IconAdaptation {
    /// Returns `Some(self.is_dark)` only when [`Self::needs_adaptation`] is `true`; otherwise `None`.
    #[must_use]
    pub const fn icon_is_dark_hint(&self) -> Option<bool> {
        if self.needs_adaptation {
            Some(self.is_dark)
        } else {
            None
        }
    }
}

/// Analyzes raw RGBA (`[r, g, b, a]`) pixels using ZTools's 1,600-point sampling heuristic.
///
/// # Examples
///
/// ```
/// use aitools_native::icon_analysis::analyze_rgba_pixels;
///
/// // 8x8 icon: half transparent border, half solid near-black silhouette (32 opaque pixels > 20)
/// let mut rgba = vec![0u8; 8 * 8 * 4];
/// for px in rgba.chunks_exact_mut(4).skip(32) {
///     px.copy_from_slice(&[16, 16, 16, 255]);
/// }
/// let res = analyze_rgba_pixels(8, 8, &rgba);
/// assert_eq!(res.icon_is_dark_hint(), Some(true));
/// ```
#[must_use]
pub fn analyze_rgba_pixels(width: u32, height: u32, rgba: &[u8]) -> IconAdaptation {
    let total_pixels = (width as usize).saturating_mul(height as usize);
    let expected_bytes = total_pixels.saturating_mul(4);
    let usable_bytes = rgba.len().min(expected_bytes);
    if total_pixels == 0 || usable_bytes < 4 {
        return IconAdaptation::default();
    }

    let pixels = &rgba[..usable_bytes];
    let step = (total_pixels / TARGET_SAMPLES).max(1);
    let byte_stride = 4usize.saturating_mul(step);

    let mut color_counts: HashMap<(u8, u8, u8), usize> = HashMap::new();
    let mut opaque_pixels = 0usize;
    let mut total_sampled = 0usize;
    let mut main_rgb = (0u8, 0u8, 0u8);
    let mut max_count = 0usize;

    let mut idx = 0usize;
    while let Some(px) = pixels.get(idx..idx + 4) {
        total_sampled += 1;
        let a = px[3];
        if a > ALPHA_THRESHOLD {
            opaque_pixels += 1;
            let rgb = (px[0], px[1], px[2]);
            let count = color_counts.entry(rgb).or_insert(0);
            *count += 1;
            if *count > max_count {
                max_count = *count;
                main_rgb = rgb;
            }
        }
        idx = idx.saturating_add(byte_stride);
    }

    if opaque_pixels == 0 || total_sampled == 0 {
        return IconAdaptation::default();
    }

    let (main_r, main_g, main_b) = main_rgb;
    let mut similar_pixels = 0usize;
    let mut idx = 0usize;
    while let Some(px) = pixels.get(idx..idx + 4) {
        if px[3] > ALPHA_THRESHOLD {
            let dr = f64::from(px[0]) - f64::from(main_r);
            let dg = f64::from(px[1]) - f64::from(main_g);
            let db = f64::from(px[2]) - f64::from(main_b);
            let distance = (dr * dr + dg * dg + db * db).sqrt();
            if distance < COLOR_DISTANCE_THRESHOLD {
                similar_pixels += 1;
            }
        }
        idx = idx.saturating_add(byte_stride);
    }

    let total_sampled_f64 = f64::from(u32::try_from(total_sampled).unwrap_or(u32::MAX));
    let opaque_f64 = f64::from(u32::try_from(opaque_pixels).unwrap_or(u32::MAX));
    let similar_f64 = f64::from(u32::try_from(similar_pixels).unwrap_or(u32::MAX));
    let transparency_ratio = (total_sampled_f64 - opaque_f64) / total_sampled_f64;
    let similarity_ratio = similar_f64 / opaque_f64;
    let is_pure_color_icon = similarity_ratio > MIN_SIMILARITY_RATIO
        && transparency_ratio > MIN_TRANSPARENCY_RATIO
        && opaque_pixels > MIN_OPAQUE_PIXELS;

    if !is_pure_color_icon {
        return IconAdaptation::default();
    }

    let luminance =
        (0.299 * f64::from(main_r) + 0.587 * f64::from(main_g) + 0.114 * f64::from(main_b)) / 255.0;
    let is_dark = luminance < 0.5;
    let main_color = format!("#{main_r:02x}{main_g:02x}{main_b:02x}");

    IconAdaptation {
        is_simple_icon: true,
        main_color: Some(main_color),
        is_dark,
        needs_adaptation: true,
    }
}

/// Decodes encoded raster icon bytes (`png`, `jpeg`, `tiff`) and runs [`analyze_rgba_pixels`].
///
/// Corrupt, empty, or unsupported payloads safely return [`IconAdaptation::default`].
#[must_use]
pub fn analyze_icon_bytes(bytes: &[u8]) -> IconAdaptation {
    if bytes.is_empty() {
        return IconAdaptation::default();
    }
    let Ok(img) = image::load_from_memory(bytes) else {
        return IconAdaptation::default();
    };
    let rgba = img.to_rgba8();
    analyze_rgba_pixels(rgba.width(), rgba.height(), rgba.as_raw())
}

/// Reads an icon file from `path` and runs [`analyze_icon_bytes`].
///
/// Missing, unreadable, oversized (`> 16 MiB`), or non-raster files safely return
/// [`IconAdaptation::default`].
#[must_use]
pub fn analyze_icon_path(path: &Path) -> IconAdaptation {
    let Ok(meta) = std::fs::metadata(path) else {
        return IconAdaptation::default();
    };
    if !meta.is_file() || meta.len() == 0 || meta.len() > MAX_ICON_FILE_BYTES {
        return IconAdaptation::default();
    }
    let Ok(bytes) = std::fs::read(path) else {
        return IconAdaptation::default();
    };
    analyze_icon_bytes(&bytes)
}

/// Decodes a `data:image/...;base64,...` icon URI and runs [`analyze_icon_bytes`].
///
/// Non-base64, non-image, SVG, oversized (`> 16 MiB`), or malformed data URIs safely return
/// [`IconAdaptation::default`].
#[must_use]
pub fn analyze_icon_data_url(data_url: &str) -> IconAdaptation {
    let trimmed = data_url.trim();
    let Some((header, payload)) = trimmed.split_once(',') else {
        return IconAdaptation::default();
    };
    let header_lower = header.to_ascii_lowercase();
    if !header_lower.starts_with("data:image/")
        || header_lower.starts_with("data:image/svg+xml")
        || !header_lower.contains(";base64")
    {
        return IconAdaptation::default();
    }
    let payload_trimmed = payload.trim();
    if payload_trimmed.is_empty() || payload_trimmed.len() > MAX_DATA_URL_BASE64_BYTES {
        return IconAdaptation::default();
    }
    let decoded = match BASE64_STANDARD.decode(payload_trimmed) {
        Ok(bytes) => bytes,
        Err(_) => {
            let compact: String = payload_trimmed
                .chars()
                .filter(|c| !c.is_ascii_whitespace())
                .collect();
            let Ok(bytes) = BASE64_STANDARD.decode(compact.as_bytes()) else {
                return IconAdaptation::default();
            };
            bytes
        }
    };
    if (decoded.len() as u64) > MAX_ICON_FILE_BYTES {
        return IconAdaptation::default();
    }
    analyze_icon_bytes(&decoded)
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use super::*;
    use image::{DynamicImage, ImageFormat, Rgba, RgbaImage};
    use tempfile::TempDir;

    fn encode_png(img: &RgbaImage) -> Vec<u8> {
        let mut buf = Cursor::new(Vec::new());
        DynamicImage::ImageRgba8(img.clone())
            .write_to(&mut buf, ImageFormat::Png)
            .unwrap();
        buf.into_inner()
    }

    fn silhouette_png(size: u32, fg: [u8; 4]) -> Vec<u8> {
        let mut img = RgbaImage::from_pixel(size, size, Rgba([0, 0, 0, 0]));
        let lo = size / 4;
        let hi = (size * 3) / 4;
        for y in lo..hi {
            for x in lo..hi {
                img.put_pixel(x, y, Rgba(fg));
            }
        }
        encode_png(&img)
    }

    #[test]
    fn dark_monochrome_png_needs_adaptation_and_is_dark() {
        let bytes = silhouette_png(32, [18, 22, 26, 255]);
        let res = analyze_icon_bytes(&bytes);
        assert_eq!(
            res,
            IconAdaptation {
                is_simple_icon: true,
                main_color: Some("#12161a".to_string()),
                is_dark: true,
                needs_adaptation: true,
            }
        );
        assert_eq!(res.icon_is_dark_hint(), Some(true));
    }

    #[test]
    fn light_monochrome_png_needs_adaptation_and_is_not_dark() {
        let bytes = silhouette_png(32, [242, 245, 248, 255]);
        let res = analyze_icon_bytes(&bytes);
        assert_eq!(
            res,
            IconAdaptation {
                is_simple_icon: true,
                main_color: Some("#f2f5f8".to_string()),
                is_dark: false,
                needs_adaptation: true,
            }
        );
        assert_eq!(res.icon_is_dark_hint(), Some(false));
    }

    #[test]
    fn gradient_icon_does_not_need_adaptation() {
        let mut img = RgbaImage::from_pixel(32, 32, Rgba([0, 0, 0, 0]));
        for y in 8..24 {
            for x in 8..24 {
                let r = u8::try_from(((x - 8) * 16).min(255)).unwrap_or(255);
                let b = u8::try_from(((y - 8) * 16).min(255)).unwrap_or(255);
                img.put_pixel(x, y, Rgba([r, 80, b, 255]));
            }
        }
        let res = analyze_icon_bytes(&encode_png(&img));
        assert_eq!(res, IconAdaptation::default());
        assert_eq!(res.icon_is_dark_hint(), None);
    }

    #[test]
    fn full_bleed_opaque_square_does_not_need_adaptation() {
        let img = RgbaImage::from_pixel(32, 32, Rgba([12, 12, 12, 255]));
        let res = analyze_icon_bytes(&encode_png(&img));
        assert_eq!(res, IconAdaptation::default());
        assert_eq!(res.icon_is_dark_hint(), None);
    }

    #[test]
    fn corrupt_bytes_and_empty_inputs_return_default_without_panic() {
        assert_eq!(analyze_icon_bytes(&[]), IconAdaptation::default());
        assert_eq!(
            analyze_icon_bytes(b"not-a-valid-png"),
            IconAdaptation::default()
        );
        assert_eq!(analyze_rgba_pixels(0, 0, &[]), IconAdaptation::default());
        assert_eq!(
            analyze_rgba_pixels(16, 16, &[0, 0, 0]),
            IconAdaptation::default()
        );
    }

    #[test]
    fn sampling_step_path_and_data_url_work_consistently() {
        let bytes = silhouette_png(128, [30, 30, 30, 255]);
        let from_bytes = analyze_icon_bytes(&bytes);
        assert!(from_bytes.needs_adaptation);
        assert!(from_bytes.is_dark);

        let dir = TempDir::new().unwrap();
        let file_path = dir.path().join("mono.png");
        std::fs::write(&file_path, &bytes).unwrap();
        assert_eq!(analyze_icon_path(&file_path), from_bytes);
        assert_eq!(
            analyze_icon_path(&dir.path().join("missing.png")),
            IconAdaptation::default()
        );

        let b64 = BASE64_STANDARD.encode(&bytes);
        let data_url = format!("data:image/png;base64,{b64}");
        assert_eq!(analyze_icon_data_url(&data_url), from_bytes);
        assert_eq!(
            analyze_icon_data_url(&format!("  DATA:IMAGE/PNG;BASE64, {b64} \n")),
            from_bytes,
            "case-insensitive RFC 2397 header and surrounding whitespace must decode cleanly"
        );
        let wrapped_b64 = b64
            .as_bytes()
            .chunks(40)
            .map(|c| std::str::from_utf8(c).unwrap())
            .collect::<Vec<_>>()
            .join("\n");
        assert_eq!(
            analyze_icon_data_url(&format!("data:image/png;base64,{wrapped_b64}")),
            from_bytes,
            "base64 payload with embedded newlines must decode cleanly"
        );
        assert_eq!(
            analyze_icon_data_url("data:image/svg+xml;base64,PHN2Zz48L3N2Zz4="),
            IconAdaptation::default()
        );
        assert_eq!(
            analyze_icon_data_url("data:image/png,raw-non-base64"),
            IconAdaptation::default()
        );

        let oversized_payload = "A".repeat(MAX_DATA_URL_BASE64_BYTES + 4);
        assert_eq!(
            analyze_icon_data_url(&format!("data:image/png;base64,{oversized_payload}")),
            IconAdaptation::default()
        );
    }

    #[test]
    fn heuristic_thresholds_enforce_strict_boundaries() {
        // Build a width x 1 RGBA slice where opaque_count pixels are primary dark monochrome
        // and the remainder are transparent or outlier-colored.
        let make_row = |total: usize, opaque: usize, alpha: u8, outlier: usize, rgb: [u8; 3]| {
            let mut rgba = vec![0u8; total * 4];
            for i in 0..opaque {
                let offset = i * 4;
                let color = if i < outlier {
                    [200, 200, 200] // distant from [10, 10, 10]
                } else {
                    rgb
                };
                rgba[offset] = color[0];
                rgba[offset + 1] = color[1];
                rgba[offset + 2] = color[2];
                rgba[offset + 3] = alpha;
            }
            rgba
        };

        let cases: &[(&str, Vec<u8>, u32, Option<bool>)] = &[
            (
                "opaque_pixels == 20 (strict > 20 fails)",
                make_row(40, 20, 255, 0, [10, 10, 10]),
                40,
                None,
            ),
            (
                "opaque_pixels == 21 passes",
                make_row(40, 21, 255, 0, [10, 10, 10]),
                40,
                Some(true),
            ),
            (
                "alpha == 20 (strict > 20 fails)",
                make_row(40, 30, 20, 0, [10, 10, 10]),
                40,
                None,
            ),
            (
                "alpha == 21 passes",
                make_row(40, 30, 21, 0, [10, 10, 10]),
                40,
                Some(true),
            ),
            (
                "transparency_ratio == 0.10 (10/100, strict > 0.10 fails)",
                make_row(100, 90, 255, 0, [10, 10, 10]),
                100,
                None,
            ),
            (
                "transparency_ratio == 0.11 (11/100) passes",
                make_row(100, 89, 255, 0, [10, 10, 10]),
                100,
                Some(true),
            ),
            (
                "similarity_ratio == 0.85 (68/80, strict > 0.85 fails)",
                make_row(100, 80, 255, 12, [10, 10, 10]),
                100,
                None,
            ),
            (
                "similarity_ratio == 0.8625 (69/80) passes",
                make_row(100, 80, 255, 11, [10, 10, 10]),
                100,
                Some(true),
            ),
            (
                "mid-gray above luminance 0.50 is light",
                make_row(40, 25, 255, 0, [130, 130, 130]),
                40,
                Some(false),
            ),
        ];

        for (label, rgba, width, expected_hint) in cases {
            let got = analyze_rgba_pixels(*width, 1, rgba).icon_is_dark_hint();
            assert_eq!(got, *expected_hint, "boundary case failed: {label}");
        }

        // Euclidean color distance < 30.0 (29, 0, 0) vs >= 30.0 (30, 0, 0)
        let mut near_rgb = make_row(40, 25, 255, 0, [10, 10, 10]);
        for i in 0..6 {
            // 6/25 = 24% pixels shifted by delta=29 along R (< 30.0 -> still 100% similar)
            near_rgb[i * 4] = 39;
        }
        assert_eq!(
            analyze_rgba_pixels(40, 1, &near_rgb).icon_is_dark_hint(),
            Some(true)
        );
        let mut far_rgb = make_row(40, 25, 255, 0, [10, 10, 10]);
        for i in 0..6 {
            // 6/25 = 24% pixels shifted by delta=30 along R (not < 30.0 -> similarity 19/25 = 0.76 <= 0.85)
            far_rgb[i * 4] = 40;
        }
        assert_eq!(
            analyze_rgba_pixels(40, 1, &far_rgb).icon_is_dark_hint(),
            None
        );
    }
}
