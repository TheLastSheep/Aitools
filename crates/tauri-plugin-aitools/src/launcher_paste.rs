//! Read native copied files without broadening the guest or diagnostics capabilities.

use std::path::Path;

use aitools_core::{matcher::validate_files, MediaFile, MAX_MEDIA_FILES};
use aitools_native::context::{ClipboardProvider, CopiedFileEntry};
use tauri::{Runtime, State, Webview};

use crate::AitoolsState;

#[tauri::command]
pub(crate) async fn read_launcher_copied_files<R: Runtime>(
    trace_id: String,
    webview: Webview<R>,
    state: State<'_, AitoolsState>,
) -> Result<Option<Vec<String>>, String> {
    ensure_main(webview.label())?;
    if !cfg!(target_os = "macos") {
        return Ok(None);
    }
    let clipboard = state.sessions.clipboard();
    let span = tracing::info_span!("read_launcher_copied_files", trace_id = %trace_id, plugin_id = "system-launcher");
    tauri::async_runtime::spawn_blocking(move || {
        span.in_scope(|| copied_paths(clipboard.as_ref()).map(Some))
    })
    .await
    .map_err(|_| "Clipboard task did not complete".to_owned())?
}

#[derive(serde::Serialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub(crate) enum NativePaste {
    #[cfg(target_os = "macos")]
    Empty,
    #[cfg(target_os = "macos")]
    Files { paths: Vec<String> },
    #[cfg(target_os = "macos")]
    Image { data_url: String },
}

#[tauri::command]
pub(crate) async fn read_launcher_native_paste<R: Runtime>(
    trace_id: String,
    allow_image: bool,
    webview: Webview<R>,
) -> Result<Option<NativePaste>, String> {
    ensure_main(webview.label())?;
    let span = tracing::info_span!("read_launcher_native_paste", trace_id = %trace_id, plugin_id = "system-launcher");
    #[cfg(target_os = "macos")]
    {
        use aitools_native::macos_launcher_paste::{read_launcher_paste, NativePasteSelection};
        static ACTIVE_READ: std::sync::Mutex<()> = std::sync::Mutex::new(());
        tauri::async_runtime::spawn_blocking(move || {
            span.in_scope(|| {
                let _active = ACTIVE_READ
                    .try_lock()
                    .map_err(|_| "Native paste read is busy".to_owned())?;
                let selection = read_launcher_paste(allow_image).map_err(|err| err.to_string())?;
                Ok(Some(match selection {
                    None => NativePaste::Empty,
                    Some(NativePasteSelection::Files(files)) => NativePaste::Files {
                        paths: paths_from_entries(files)?,
                    },
                    Some(NativePasteSelection::Image(data_url)) => NativePaste::Image { data_url },
                }))
            })
        })
        .await
        .map_err(|_| "Native paste task did not complete".to_owned())?
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _unsupported = (span, allow_image);
        Ok(None)
    }
}

fn ensure_main(label: &str) -> Result<(), String> {
    if label == "main" {
        return Ok(());
    }
    Err("Only the main launcher may read native paste data".into())
}

fn copied_paths(clipboard: &dyn ClipboardProvider) -> Result<Vec<String>, String> {
    let files = clipboard
        .get_copied_files()
        .map_err(|_| "Cannot read copied files".to_owned())?;
    paths_from_entries(files)
}

fn paths_from_entries(files: Vec<CopiedFileEntry>) -> Result<Vec<String>, String> {
    if files.len() > MAX_MEDIA_FILES {
        return Err("Too many copied files".into());
    }
    let files = files
        .into_iter()
        .map(|file| {
            if !Path::new(&file.path).is_absolute() {
                return Err("Invalid copied file path".to_owned());
            }
            Ok(MediaFile {
                path: file.path,
                name: file.name,
                is_file: file.is_file,
                is_directory: file.is_directory,
            })
        })
        .collect::<Result<Vec<_>, _>>()?;
    validate_files(&files).map_err(|_| "Invalid or oversized copied selection".to_owned())?;
    Ok(files.into_iter().map(|file| file.path).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use aitools_native::context::MemoryClipboard;

    #[test]
    fn spec_016_r2d_copied_file_paths_are_main_only_and_ordered(
    ) -> Result<(), Box<dyn std::error::Error>> {
        assert!(ensure_main("main").is_ok());
        for label in ["plugin-test", "dsh", "aux", ""] {
            assert!(ensure_main(label).is_err());
        }
        let capability: serde_json::Value = serde_json::from_str(include_str!(
            "../../../src-tauri/capabilities/launcher-paste.json"
        ))?;
        assert_eq!(capability["webviews"], serde_json::json!(["main"]));
        assert_eq!(
            capability["permissions"],
            serde_json::json!(["aitools:allow-read-launcher-copied-files"])
        );
        for permissions in [
            include_str!("../permissions/default.toml"),
            include_str!("../permissions/guest-sandbox.toml"),
        ] {
            assert!(!permissions.contains("allow-read-launcher-copied-files"));
        }

        let home = tempfile::tempdir()?;
        let path = home.path().join("文档.txt");
        std::fs::write(&path, "test")?;
        let paths = vec![
            path.to_str().unwrap().into(),
            home.path().to_str().unwrap().into(),
        ];
        let clipboard = MemoryClipboard::with_text("not a file path");
        assert!(copied_paths(&clipboard).unwrap().is_empty());
        clipboard.set_copied_files(&paths)?;
        assert_eq!(copied_paths(&clipboard).unwrap(), paths);
        assert_eq!(clipboard.get_text()?.as_deref(), Some("not a file path"));
        Ok(())
    }

    #[test]
    fn spec_016_r2d_copied_files_reject_invalid_or_oversized_metadata(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let clipboard = MemoryClipboard::default();
        clipboard.set_copied_files(&["relative.txt".into()])?;
        assert!(copied_paths(&clipboard).is_err());
        let temp = tempfile::tempdir()?;
        let paths = vec![temp.path().to_str().unwrap().to_owned(); MAX_MEDIA_FILES + 1];
        clipboard.set_copied_files(&paths)?;
        assert!(copied_paths(&clipboard).is_err());
        Ok(())
    }

    #[test]
    fn spec_017_r3e_renderer_routes_trusted_paste_through_native_media() {
        let app = include_str!("../../../packages/renderer-svelte/src/App.svelte");
        let paste = include_str!("../../../packages/renderer-svelte/src/lib/launcherPaste.ts");
        assert!(app.contains("createLauncherPaste(store)"));
        assert!(paste.contains("event.isTrusted"));
        assert!(paste.contains("plugin:aitools|read_launcher_native_paste"));
        assert!(paste.contains("store.setNativeFilePaths(selection.paths)"));
    }
}

#[cfg(test)]
mod native_paste_contract {
    #[test]
    fn spec_016_r2e_native_paste_capability_is_main_only() {
        assert!(super::ensure_main("main").is_ok());
        assert!(super::ensure_main("dsh").is_err());
        assert!(super::ensure_main("plugin-ocr-new").is_err());
        let capability: serde_json::Value = serde_json::from_str(include_str!(
            "../../../src-tauri/capabilities/launcher-native-paste.json"
        ))
        .unwrap();
        assert_eq!(capability["webviews"], serde_json::json!(["main"]));
        assert_eq!(
            capability["permissions"],
            serde_json::json!(["aitools:allow-read-launcher-native-paste"])
        );
        for permissions in [
            include_str!("../permissions/default.toml"),
            include_str!("../permissions/guest-sandbox.toml"),
        ] {
            assert!(!permissions.contains("allow-read-launcher-native-paste"));
        }
    }

    #[test]
    fn spec_017_r3f_native_image_reuses_existing_paste_path() {
        let paste = include_str!("../../../packages/renderer-svelte/src/lib/launcherPaste.ts");
        assert!(paste.contains("readSelection(traceId, !text && files.length === 0)"));
        assert!(paste.contains("store.setPastedImage(nativeImage)"));
    }
}
