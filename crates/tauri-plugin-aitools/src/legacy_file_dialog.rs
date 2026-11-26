//! Native builder adapter for legacy file-dialog options (`SPEC-015-R6`).

use serde_json::Value;
use tauri::{AppHandle, Runtime};
use tauri_plugin_dialog::{DialogExt, FileDialogBuilder};

#[derive(Debug, PartialEq, Eq)]
struct FileFilter<'a> {
    name: &'a str,
    extensions: Vec<&'a str>,
}

fn file_filters(options: &Value) -> Vec<FileFilter<'_>> {
    let Some(groups) = options.get("filters").and_then(Value::as_array) else {
        return Vec::new();
    };
    let mut filters = Vec::new();
    for group in groups {
        let Some(name) = group.get("name").and_then(Value::as_str) else {
            continue;
        };
        if name.trim().is_empty() {
            continue;
        }
        let Some(entries) = group.get("extensions").and_then(Value::as_array) else {
            continue;
        };
        let extensions = entries
            .iter()
            .filter_map(Value::as_str)
            .filter(|extension| !extension.trim().is_empty())
            .collect::<Vec<_>>();
        if extensions.contains(&"*") {
            return Vec::new();
        }
        if !extensions.is_empty() {
            filters.push(FileFilter { name, extensions });
        }
    }
    filters
}

#[derive(Debug, PartialEq, Eq)]
struct OpenMode {
    directories: bool,
    multiple: bool,
}

fn open_mode(options: &Value) -> OpenMode {
    let mut open_file = false;
    let mut open_directory = false;
    let mut multiple = false;
    for property in options
        .get("properties")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
    {
        match property {
            "openFile" => open_file = true,
            "openDirectory" => open_directory = true,
            "multiSelections" => multiple = true,
            _ => {}
        }
    }
    OpenMode {
        directories: open_directory && !open_file,
        multiple,
    }
}

fn base_picker<R: Runtime>(app: &AppHandle<R>, options: &Value) -> FileDialogBuilder<R> {
    let mut picker = app.dialog().file();
    if let Some(title) = options.get("title").and_then(Value::as_str) {
        picker = picker.set_title(title);
    }
    if let Some(dir) = options.get("defaultPath").and_then(Value::as_str) {
        picker = picker.set_directory(dir);
    }
    picker
}

fn file_picker<R: Runtime>(app: &AppHandle<R>, options: &Value) -> FileDialogBuilder<R> {
    let mut picker = base_picker(app, options);
    for filter in file_filters(options) {
        picker = picker.add_filter(filter.name, &filter.extensions);
    }
    picker
}

pub(super) fn open<R: Runtime>(app: &AppHandle<R>, options: &Value) -> Option<Vec<String>> {
    let mode = open_mode(options);
    let paths = match (mode.directories, mode.multiple) {
        #[cfg(not(any(target_os = "android", target_os = "ios")))]
        (true, true) => base_picker(app, options).blocking_pick_folders(),
        #[cfg(not(any(target_os = "android", target_os = "ios")))]
        (true, false) => base_picker(app, options)
            .blocking_pick_folder()
            .map(|path| vec![path]),
        (_, true) => file_picker(app, options).blocking_pick_files(),
        (_, false) => file_picker(app, options)
            .blocking_pick_file()
            .map(|path| vec![path]),
    }?;
    Some(paths.into_iter().map(|path| path.to_string()).collect())
}

pub(super) fn save<R: Runtime>(app: &AppHandle<R>, options: &Value) -> Option<String> {
    file_picker(app, options)
        .blocking_save_file()
        .map(|file| file.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn spec_015_r6c_selects_directory_only_picker_mode() {
        let cases = [
            (json!({}), false, false),
            (json!({"properties": "openDirectory"}), false, false),
            (
                json!({"properties": ["openFile", "multiSelections"]}),
                false,
                true,
            ),
            (json!({"properties": ["openDirectory"]}), true, false),
            (
                json!({"properties": [null, "multiSelections", "openDirectory"]}),
                true,
                true,
            ),
            (
                json!({"properties": ["openDirectory", "openFile"]}),
                false,
                false,
            ),
        ];
        for (options, directories, multiple) in cases {
            assert_eq!(
                open_mode(&options),
                OpenMode {
                    directories,
                    multiple
                }
            );
        }
    }

    #[test]
    fn spec_015_r6b_preserves_native_file_filters() {
        let options = json!({"filters": [
            {"name": "图片", "extensions": ["png", false, "JPG", "", "   ", "webp"]},
            {"name": "Missing extensions"},
            {"extensions": ["*"]},
            {"name": "   ", "extensions": ["*"]},
            {"name": "No usable entries", "extensions": [null]},
            {"name": "Documents", "extensions": ["pdf", "TXT"]}
        ]});
        assert_eq!(
            file_filters(&options),
            [
                FileFilter {
                    name: "图片",
                    extensions: vec!["png", "JPG", "webp"]
                },
                FileFilter {
                    name: "Documents",
                    extensions: vec!["pdf", "TXT"]
                },
            ]
        );
        for options in [
            json!({}),
            json!({"filters": "invalid"}),
            json!({"filters": []}),
        ] {
            assert!(file_filters(&options).is_empty());
        }
    }

    #[test]
    fn spec_015_r6b_wildcard_leaves_the_native_picker_unrestricted() {
        let options = json!({"filters": [
            {"name": "Images", "extensions": ["png"]},
            {"name": "All Files", "extensions": ["*"]}
        ]});
        assert!(file_filters(&options).is_empty());
    }
}
