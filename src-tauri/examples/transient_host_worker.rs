// Unbundled, isolated execution of the real Tauri host to test clean lifecycle and persistence.

#[cfg(target_os = "macos")]
#[path = "support/indexed_html_host.rs"]
mod indexed_html_host;
#[cfg(target_os = "macos")]
#[path = "support/native_text_protocol.rs"]
mod native_text_protocol;
#[cfg(target_os = "macos")]
#[path = "support/transient_dialog_host.rs"]
mod transient_dialog_host;
#[cfg(target_os = "macos")]
#[path = "support/transient_html_host.rs"]
mod transient_html_host;
#[cfg(target_os = "macos")]
#[path = "support/transient_html_protocol.rs"]
mod transient_html_protocol;
#[cfg(target_os = "macos")]
#[path = "support/transient_list_host.rs"]
mod transient_list_host;
#[cfg(target_os = "macos")]
#[path = "support/transient_list_protocol.rs"]
mod transient_list_protocol;
#[cfg(target_os = "macos")]
#[path = "support/transient_ocr_host.rs"]
mod transient_ocr_host;

#[cfg(target_os = "macos")]
#[path = "support/native_text_host.rs"]
mod native_text_host;
#[cfg(target_os = "macos")]
#[path = "support/preview_guest_lease.rs"]
mod preview_guest_lease;

#[cfg(target_os = "macos")]
mod worker {
    use std::io::{self, BufRead, Read, Write};
    use std::path::PathBuf;

    use aitools_core::Document;
    use anyhow::{ensure, Context};
    use serde_json::json;
    use tauri::{AppHandle, Manager, Wry};
    use tauri_plugin_aitools::AitoolsState;

    use crate::transient_list_host::MainSurface;

    const NAMESPACE: &str = "transient-host-control";
    const DOCUMENT: &str = "lifecycle-fixture-v1";

    pub fn run() -> anyhow::Result<()> {
        let args: Vec<_> = std::env::args_os().skip(1).collect();
        if cfg!(feature = "native-preview") && args == ["--user-indexed-plugin"] {
            // SPEC-016-R7: the ordinary profile; no fixture marker or lifecycle document.
            let home = PathBuf::from(std::env::var_os("HOME").context("HOME is required")?);
            ensure!(
                home.is_absolute() && home.canonicalize()? == home,
                "user HOME must be canonical"
            );
            return aitools_desktop_lib::run_transient_companion_host(
                crate::native_text_host::ready_preview,
            );
        }
        let home = std::env::var_os("HOME").context("isolated HOME is required")?;
        ensure!(std::env::var_os("CFFIXED_USER_HOME").as_ref() == Some(&home));
        let home = PathBuf::from(home);
        // Never write the diagnostic document into an ordinary desktop profile.
        ensure!(home.join(".aitools-transient-fixture").is_file());
        if args
            .first()
            .is_some_and(|arg| arg == "--exercise-upstream-ocr")
        {
            use crate::transient_ocr_host::Input;

            ensure!(
                args.len() == 3,
                "expected a loopback port and a fixture input kind"
            );
            let port = args[1].to_str().context("invalid loopback port")?.parse()?;
            let input = match args[2].to_str() {
                Some("img") => Input::Image,
                Some("files") => Input::File,
                _ => anyhow::bail!("unsupported OCR fixture input"),
            };
            aitools_desktop_lib::run_transient_companion_host(move |app| {
                crate::transient_ocr_host::ready(app, &home, port, input);
            })
        } else if args == ["--exercise-native-dialogs"] {
            aitools_desktop_lib::run_transient_companion_host(crate::transient_dialog_host::ready)
        } else if cfg!(feature = "native-preview") && args == ["--packaged-indexed-plugin"] {
            aitools_desktop_lib::run_transient_companion_host(
                crate::native_text_host::ready_preview,
            )
        } else if args == ["--exercise-indexed-plugin"] {
            aitools_desktop_lib::run_transient_companion_host(
                crate::native_text_host::ready_automatic,
            )
        } else if args == ["--exercise-indexed-text"] {
            aitools_desktop_lib::run_transient_companion_host(crate::native_text_host::ready)
        } else if args == ["--exercise-indexed-html"] {
            aitools_desktop_lib::run_transient_companion_host(crate::indexed_html_host::ready)
        } else if args == ["--exercise-visible-html"] {
            aitools_desktop_lib::run_transient_companion_host(
                crate::transient_html_host::ready_visible,
            )
        } else if args == ["--exercise-html-no-webview"] {
            aitools_desktop_lib::run_transient_companion_host(crate::transient_html_host::ready)
        } else if args == ["--exercise-list-no-webview"] {
            aitools_desktop_lib::run_transient_companion_host(|app| {
                list_ready(app, MainSurface::Absent)
            })
        } else if args == ["--exercise-list"] {
            aitools_desktop_lib::run_transient_host(|app| list_ready(app, MainSurface::Hidden))
        } else {
            ensure!(
                args == ["--exercise-host"],
                "invalid transient host fixture"
            );
            aitools_desktop_lib::run_transient_host(ready)
        }
    }

    fn list_ready(app: &AppHandle<Wry>, surface: MainSurface) {
        let controller = app.clone();
        if let Err(error) = verify_state(app, surface).and_then(|(persisted, entries)| {
            std::thread::Builder::new()
                .name("transient-list-fixture".into())
                .spawn(move || {
                    let code = match crate::transient_list_host::serve(
                        &controller,
                        persisted,
                        entries,
                        surface,
                    ) {
                        Ok(()) => 0,
                        Err(error) => {
                            eprintln!("Transient list fixture failed: {error:#}");
                            2
                        }
                    };
                    controller.exit(code);
                })?;
            Ok(())
        }) {
            eprintln!("Transient list readiness failed: {error:#}");
            app.exit(2);
        }
    }

    fn ready(app: &AppHandle<Wry>) {
        let controller = app.clone();
        if let Err(error) =
            verify_state(app, MainSurface::Hidden).and_then(|(persisted, entries)| {
                let mut out = io::stdout().lock();
                writeln!(
                    out,
                    "{}",
                    json!({ "event": "host_ready", "persisted": persisted, "entries": entries })
                )?;
                out.flush()?;
                std::thread::Builder::new()
                    .name("transient-fixture-control".into())
                    .spawn(move || {
                        let mut command = Vec::new();
                        let read = io::stdin().lock().take(32).read_until(b'\n', &mut command);
                        let code = if read.is_ok()
                            && (command == b"{\"close\":true}\n" || command.is_empty())
                        {
                            0
                        } else {
                            2
                        };
                        controller.exit(code);
                    })?;
                Ok(())
            })
        {
            eprintln!("Transient host readiness failed: {error}");
            app.exit(2);
        }
    }

    fn verify_state(app: &AppHandle<Wry>, surface: MainSurface) -> anyhow::Result<(bool, usize)> {
        surface.verify(app)?;
        let state = app.state::<AitoolsState>();
        ensure!(state.mounts.get_root("json-codec").is_some());
        let entries = state
            .search_index
            .read()
            .map_err(|_| anyhow::anyhow!("search index unavailable"))?
            .len();
        let previous = state.storage.get_doc(NAMESPACE, DOCUMENT)?;
        let data = json!({"value": "transient re-open fixture"});
        if let Some(document) = previous {
            ensure!(
                document.data == data,
                "isolated state did not survive host exit"
            );
            return Ok((true, entries));
        }
        state.storage.put_doc(
            NAMESPACE,
            Document {
                id: DOCUMENT.to_owned(),
                rev: None,
                data,
            },
        )?;
        Ok((false, entries))
    }
}

#[cfg(target_os = "macos")]
fn main() -> anyhow::Result<()> {
    worker::run()
}

#[cfg(not(target_os = "macos"))]
fn main() {
    eprintln!("the transient host experiment requires macOS");
    std::process::exit(2);
}
