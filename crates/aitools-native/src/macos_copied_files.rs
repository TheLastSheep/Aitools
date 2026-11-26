//! Decode the native file-URL pasteboard representation without modifying it.

use std::path::Path;

use objc2::rc::Retained;
use objc2_app_kit::{NSPasteboard, NSPasteboardTypeFileURL};
use objc2_foundation::{NSInteger, NSURL};

use crate::context::{build_copied_file_entry, CopiedFileEntry};

pub(crate) fn read_general() -> Vec<CopiedFileEntry> {
    objc2::rc::autoreleasepool(|_| {
        let board = NSPasteboard::generalPasteboard();
        read_entries(&board, board.changeCount())
    })
}

pub(crate) fn read_entries(board: &NSPasteboard, generation: NSInteger) -> Vec<CopiedFileEntry> {
    if generation != board.changeCount() {
        return Vec::new();
    }
    // SAFETY: This is an immutable AppKit type constant with static lifetime.
    let file_type = unsafe { NSPasteboardTypeFileURL };
    let Some(items) = board.pasteboardItems() else {
        return Vec::new();
    };
    let paths: Vec<_> = items
        .iter()
        .filter_map(|item| item.stringForType(file_type))
        .filter_map(|value| NSURL::URLWithString(&value))
        .filter_map(local_path)
        .collect();
    if generation != board.changeCount() {
        return Vec::new();
    }
    paths
        .iter()
        .map(|path| build_copied_file_entry(path))
        .filter(|entry| entry.is_file || entry.is_directory)
        .collect()
}

fn local_path(url: Retained<NSURL>) -> Option<String> {
    if !url.isFileURL()
        || url.host().is_some_and(|host| {
            let host = host.to_string();
            !host.is_empty() && !host.eq_ignore_ascii_case("localhost")
        })
    {
        return None;
    }
    let path = url.path()?.to_string();
    Path::new(&path).is_absolute().then_some(path)
}

#[cfg(test)]
mod tests {
    use std::fs;

    use objc2::runtime::ProtocolObject;
    use objc2_app_kit::{NSPasteboardItem, NSPasteboardWriting};
    use objc2_foundation::{NSArray, NSString};
    use tempfile::tempdir;

    use super::{
        read_entries, CopiedFileEntry, NSPasteboard, NSPasteboardTypeFileURL, Path, Retained, NSURL,
    };

    fn file_url(path: &Path) -> Retained<NSString> {
        NSURL::fileURLWithPath(&NSString::from_str(path.to_str().unwrap()))
            .absoluteString()
            .unwrap()
    }

    fn typed_item(
        ty: &NSString,
        value: &NSString,
    ) -> Retained<ProtocolObject<dyn NSPasteboardWriting>> {
        let item = NSPasteboardItem::new();
        assert!(item.setString_forType(value, ty));
        ProtocolObject::from_retained(item)
    }

    #[test]
    fn spec_015_r6_copied_files_use_ordered_local_file_urls() {
        let tmp = tempdir().unwrap();
        let file = tmp.path().join("录入 % 文件.png");
        let folder = tmp.path().join("目录 with spaces");
        fs::write(&file, b"fixture, never read by the decoder").unwrap();
        fs::create_dir(&folder).unwrap();

        objc2::rc::autoreleasepool(|_| {
            // Never write to the general pasteboard. Each test uses its own board.
            let board = NSPasteboard::pasteboardWithUniqueName();
            // SAFETY: Immutable AppKit type constant.
            let ty = unsafe { NSPasteboardTypeFileURL };
            let local_file = file_url(&file);
            let path_suffix = local_file.to_string();
            let path_suffix = path_suffix.strip_prefix("file://").unwrap();
            let missing = file_url(&tmp.path().join("missing.png"));
            let values = [
                typed_item(ty, &file_url(&folder)),
                typed_item(
                    ty,
                    &NSString::from_str(&format!("https://example.invalid{path_suffix}")),
                ),
                typed_item(
                    ty,
                    &NSString::from_str(&format!("file://example.invalid{path_suffix}")),
                ),
                typed_item(ty, &NSString::from_str("relative.png")),
                typed_item(ty, &missing),
                typed_item(&NSString::from_str("public.utf8-plain-text"), &local_file),
                typed_item(ty, &local_file),
            ];
            board.clearContents();
            assert!(board.writeObjects(&NSArray::from_retained_slice(&values)));
            let generation = board.changeCount();
            let entries = read_entries(&board, generation);
            assert_eq!(
                board.changeCount(),
                generation,
                "the read must not modify the pasteboard"
            );
            board.clearContents();
            let replacement = [typed_item(ty, &local_file)];
            assert!(board.writeObjects(&NSArray::from_retained_slice(&replacement)));
            let stale = read_entries(&board, generation);
            let current = read_entries(&board, board.changeCount());
            board.clearContents();
            assert_eq!(current.len(), 1);
            assert!(
                stale.is_empty(),
                "a new pasteboard does not belong to the old snapshot"
            );
            assert_eq!(
                entries,
                [
                    CopiedFileEntry {
                        path: folder.to_str().unwrap().into(),
                        name: "目录 with spaces".into(),
                        is_file: false,
                        is_directory: true
                    },
                    CopiedFileEntry {
                        path: file.to_str().unwrap().into(),
                        name: "录入 % 文件.png".into(),
                        is_file: true,
                        is_directory: false
                    },
                ]
            );
        });
    }
}
