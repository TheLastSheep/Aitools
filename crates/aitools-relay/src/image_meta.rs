//! Image signature and metadata checks for relayed images (`SPEC-018-R5.5`).

use crate::message::ImageMime;

const PNG_SIGNATURE: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
const EXIF_ID: &[u8] = b"Exif\0\0";
const XMP_ID: &[u8] = b"http://ns.adobe.com/xap/1.0/\0";

/// `true` when the leading bytes match the declared MIME type.
pub(crate) fn magic_matches(mime: ImageMime, bytes: &[u8]) -> bool {
    match mime {
        ImageMime::Jpeg => bytes.starts_with(&[0xFF, 0xD8, 0xFF]),
        ImageMime::Png => bytes.starts_with(&PNG_SIGNATURE),
    }
}

/// `true` when the image still carries EXIF/XMP metadata (JPEG APP1, PNG `eXIf`).
///
/// The walk stops at the first scan / image-end marker or at a truncated segment.
pub(crate) fn has_metadata(mime: ImageMime, bytes: &[u8]) -> bool {
    match mime {
        ImageMime::Jpeg => jpeg_has_app1_metadata(bytes),
        ImageMime::Png => png_has_exif(bytes),
    }
}

fn jpeg_has_app1_metadata(bytes: &[u8]) -> bool {
    let mut i = 2;
    while i + 1 < bytes.len() {
        if bytes[i] != 0xFF {
            return false;
        }
        let marker = bytes[i + 1];
        if marker == 0xFF {
            i += 1;
            continue;
        }
        if marker == 0xDA || marker == 0xD9 {
            return false;
        }
        if (0xD0..=0xD7).contains(&marker) || marker == 0x01 {
            i += 2;
            continue;
        }
        let Some(len_bytes) = bytes.get(i + 2..i + 4) else {
            return false;
        };
        let len = usize::from(u16::from_be_bytes([len_bytes[0], len_bytes[1]]));
        if len < 2 {
            return false;
        }
        let Some(segment) = bytes.get(i + 4..i + 2 + len) else {
            return false;
        };
        if marker == 0xE1 && (segment.starts_with(EXIF_ID) || segment.starts_with(XMP_ID)) {
            return true;
        }
        i += 2 + len;
    }
    false
}

fn png_has_exif(bytes: &[u8]) -> bool {
    let mut i = PNG_SIGNATURE.len();
    while let Some(header) = bytes.get(i..i + 8) {
        let len = u32::from_be_bytes([header[0], header[1], header[2], header[3]]) as usize;
        let kind = &header[4..8];
        if kind == b"eXIf" {
            return true;
        }
        if kind == b"IEND" {
            return false;
        }
        let Some(next) = i.checked_add(12).and_then(|v| v.checked_add(len)) else {
            return false;
        };
        i = next;
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spec_018_r5_detects_jpeg_exif_and_png_exif_chunks() {
        let clean_jpeg = [0xFF, 0xD8, 0xFF, 0xDB, 0x00, 0x03, 0x00, 0xFF, 0xD9];
        let mut exif_jpeg = vec![0xFF, 0xD8, 0xFF, 0xE1, 0x00, 0x08];
        exif_jpeg.extend_from_slice(b"Exif\0\0");
        exif_jpeg.extend_from_slice(&[0xFF, 0xD9]);
        assert!(magic_matches(ImageMime::Jpeg, &clean_jpeg));
        assert!(!has_metadata(ImageMime::Jpeg, &clean_jpeg));
        assert!(has_metadata(ImageMime::Jpeg, &exif_jpeg));

        let chunk = |kind: &[u8; 4], data: &[u8]| {
            let mut c = (data.len() as u32).to_be_bytes().to_vec();
            c.extend_from_slice(kind);
            c.extend_from_slice(data);
            c.extend_from_slice(&[0; 4]);
            c
        };
        let mut png = PNG_SIGNATURE.to_vec();
        png.extend(chunk(b"IHDR", &[0; 13]));
        let mut exif_png = png.clone();
        png.extend(chunk(b"IEND", &[]));
        exif_png.extend(chunk(b"eXIf", b"MM\0*"));
        exif_png.extend(chunk(b"IEND", &[]));
        assert!(magic_matches(ImageMime::Png, &png));
        assert!(!magic_matches(ImageMime::Jpeg, &png));
        assert!(!has_metadata(ImageMime::Png, &png));
        assert!(has_metadata(ImageMime::Png, &exif_png));
    }
}
