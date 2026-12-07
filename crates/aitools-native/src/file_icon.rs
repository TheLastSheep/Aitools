//! Real system file icons for `system/getFileIcon` (`SPEC-015-R6g`).
//!
//! Three input forms are supported, matching the uTools API:
//!
//! * an existing path (file or directory) — `NSWorkspace.icon(forFile:)`;
//! * a bare extension such as `.txt` — a `UTType` plus `NSWorkspace.icon(forContentType:)`;
//! * the literal `folder` — the `public.folder` `UTType`.
//!
//! An input that cannot be resolved to a system icon yields `Ok(None)`, which the host answers as an empty
//! string. A genuine host or render failure is an error, so the sync shim throws and the async shim rejects
//! instead of silently answering an empty icon.

use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use crate::{NativeError, Result};

/// Largest edge, in pixels, of a rendered icon.
pub const MAX_ICON_EDGE: u32 = 128;

/// What a `getFileIcon` input resolved to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FileIconRequest {
    /// An existing filesystem path, which may be a file or a directory.
    Path(PathBuf),
    /// A bare extension, stored without its leading dot (`txt`).
    Extension(String),
    /// The literal `folder`.
    Folder,
}

/// Classifies a `getFileIcon` input.
///
/// Returns `None` when the input cannot name an icon at all: an empty string, or a path-shaped input that
/// does not exist. A bare `.ext` input is classified as [`FileIconRequest::Extension`] unless a real file of
/// that name exists in the working directory, which keeps a hidden file such as `.gitignore` usable as a
/// path.
#[must_use]
pub fn parse_file_icon_request(input: &str) -> Option<FileIconRequest> {
    if input.is_empty() {
        return None;
    }
    if input == "folder" {
        return Some(FileIconRequest::Folder);
    }
    let path_shaped = input.contains('/') || input.contains('\\') || Path::new(input).is_absolute();
    if path_shaped {
        let path = PathBuf::from(input);
        return path.exists().then_some(FileIconRequest::Path(path));
    }
    if let Some(extension) = input.strip_prefix('.') {
        if extension.is_empty() {
            return None;
        }
        if Path::new(input).is_file() {
            return Some(FileIconRequest::Path(PathBuf::from(input)));
        }
        return Some(FileIconRequest::Extension(extension.to_string()));
    }
    let path = PathBuf::from(input);
    path.exists().then_some(FileIconRequest::Path(path))
}

/// Identity of a [`FileIconRequest`] for caching.
///
/// A real path is keyed by its path, modification time and length, so an updated file invalidates its
/// cached icon. Returns `None` when the path metadata cannot be read, in which case the caller must not
/// cache the rendered icon.
#[must_use]
pub fn file_icon_cache_key(request: &FileIconRequest) -> Option<String> {
    match request {
        FileIconRequest::Path(path) => {
            let metadata = std::fs::metadata(path).ok()?;
            let modified = metadata
                .modified()
                .ok()?
                .duration_since(UNIX_EPOCH)
                .ok()?
                .as_nanos();
            Some(format!(
                "path|{}|{modified}|{}",
                path.to_string_lossy(),
                metadata.len()
            ))
        }
        FileIconRequest::Extension(extension) => Some(format!("ext|{extension}")),
        FileIconRequest::Folder => Some("folder".to_string()),
    }
}

/// Renders `request` as PNG bytes bounded to [`MAX_ICON_EDGE`].
///
/// Returns `Ok(None)` when the system knows no type for the request (for example an unknown extension).
///
/// # Errors
///
/// Returns [`NativeError::Window`] when called off the main thread (`NSWorkspace` is main-thread only),
/// when the path is not valid UTF-8, when AppKit returns no icon representation, or when the icon cannot be
/// decoded or re-encoded as PNG.
#[cfg(target_os = "macos")]
pub fn render_file_icon_png(request: &FileIconRequest) -> Result<Option<Vec<u8>>> {
    use objc2::rc::Retained;
    use objc2::MainThreadMarker;
    use objc2_app_kit::{NSImage, NSWorkspace};
    use objc2_foundation::NSString;
    use objc2_uniform_type_identifiers::{UTType, UTTypeFolder};

    let Some(_mtm) = MainThreadMarker::new() else {
        return Err(NativeError::Window(
            "file icons are main-thread only: NSWorkspace cannot be read off the main thread"
                .to_string(),
        ));
    };

    let workspace = NSWorkspace::sharedWorkspace();
    let image: Retained<NSImage> = match request {
        FileIconRequest::Path(path) => {
            let path_str = path.to_str().ok_or_else(|| {
                NativeError::Window(format!("icon path is not valid UTF-8: {path:?}"))
            })?;
            workspace.iconForFile(&NSString::from_str(path_str))
        }
        FileIconRequest::Extension(extension) => {
            let Some(content_type) =
                UTType::typeWithFilenameExtension(&NSString::from_str(extension))
            else {
                return Ok(None);
            };
            workspace.iconForContentType(&content_type)
        }
        FileIconRequest::Folder => {
            // SAFETY: immutable framework type constant with static lifetime.
            let folder = unsafe { UTTypeFolder };
            workspace.iconForContentType(folder)
        }
    };

    let tiff = image.TIFFRepresentation().ok_or_else(|| {
        NativeError::Window("NSImage returned no TIFF representation for the icon".to_string())
    })?;
    let decoded = image::load_from_memory_with_format(&tiff.to_vec(), image::ImageFormat::Tiff)
        .map_err(|err| {
            NativeError::Window(format!(
                "could not decode the icon TIFF representation: {err}"
            ))
        })?;
    let bounded = if decoded.width() > MAX_ICON_EDGE || decoded.height() > MAX_ICON_EDGE {
        decoded.resize(
            MAX_ICON_EDGE,
            MAX_ICON_EDGE,
            image::imageops::FilterType::Lanczos3,
        )
    } else {
        decoded
    };
    let mut png = Vec::new();
    bounded
        .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
        .map_err(|err| NativeError::Window(format!("could not encode the icon as PNG: {err}")))?;
    Ok(Some(png))
}

/// Renders `request` as PNG bytes bounded to [`MAX_ICON_EDGE`].
///
/// # Errors
///
/// Always returns [`NativeError::Window`]: file icons are only implemented on macOS.
#[cfg(not(target_os = "macos"))]
pub fn render_file_icon_png(_request: &FileIconRequest) -> Result<Option<Vec<u8>>> {
    Err(NativeError::Window(
        "file icons are only implemented on macOS".to_string(),
    ))
}

#[cfg(test)]
mod tests {
    use std::fs;

    use tempfile::tempdir;

    use super::{file_icon_cache_key, parse_file_icon_request, FileIconRequest};

    #[test]
    fn spec_015_r6g_file_icon_requests_classify_path_extension_and_folder() {
        let dir = tempdir().unwrap();
        let file = dir.path().join("note.txt");
        let folder = dir.path().join("sub");
        fs::write(&file, b"fixture").unwrap();
        fs::create_dir(&folder).unwrap();

        assert_eq!(parse_file_icon_request(""), None);
        assert_eq!(parse_file_icon_request("."), None);
        assert_eq!(
            parse_file_icon_request("folder"),
            Some(FileIconRequest::Folder)
        );
        // The literal is case-sensitive; `Folder` is an ordinary (missing) path.
        assert_eq!(parse_file_icon_request("Folder"), None);
        assert_eq!(
            parse_file_icon_request(".txt"),
            Some(FileIconRequest::Extension("txt".to_string()))
        );
        assert_eq!(
            parse_file_icon_request(".tar.gz"),
            Some(FileIconRequest::Extension("tar.gz".to_string()))
        );
        assert_eq!(
            parse_file_icon_request(file.to_str().unwrap()),
            Some(FileIconRequest::Path(file.clone()))
        );
        assert_eq!(
            parse_file_icon_request(folder.to_str().unwrap()),
            Some(FileIconRequest::Path(folder.clone()))
        );
        assert_eq!(
            parse_file_icon_request(dir.path().join("missing.txt").to_str().unwrap()),
            None
        );

        // A real hidden file in the working directory is a path, not an extension.
        let hidden = dir.path().join(".hidden");
        fs::write(&hidden, b"fixture").unwrap();
        assert_eq!(
            parse_file_icon_request(hidden.to_str().unwrap()),
            Some(FileIconRequest::Path(hidden))
        );
    }

    #[test]
    fn spec_015_r6g_file_icon_cache_key_tracks_path_identity() {
        let dir = tempdir().unwrap();
        let file = dir.path().join("note.txt");
        fs::write(&file, b"fixture").unwrap();

        let request = FileIconRequest::Path(file.clone());
        let first = file_icon_cache_key(&request).expect("a readable path has a cache key");
        assert!(first.starts_with("path|"));

        // Growing the file changes its identity even when the modification time does not move.
        fs::write(&file, b"fixture with more bytes").unwrap();
        let second = file_icon_cache_key(&request).expect("a readable path has a cache key");
        assert_ne!(first, second, "an updated file must invalidate its icon");

        assert_eq!(
            file_icon_cache_key(&FileIconRequest::Extension("txt".to_string())),
            Some("ext|txt".to_string())
        );
        assert_eq!(
            file_icon_cache_key(&FileIconRequest::Folder),
            Some("folder".to_string())
        );
        assert_eq!(
            file_icon_cache_key(&FileIconRequest::Path(dir.path().join("missing.txt"))),
            None
        );
    }
}
