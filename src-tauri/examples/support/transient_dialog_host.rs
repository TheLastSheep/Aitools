//! Observe and cancel only the isolated guest's actual AppKit file panels.

use std::{
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

use anyhow::{bail, ensure, Context};
use objc2::MainThreadMarker;
use objc2_app_kit::{NSApplication, NSOpenPanel, NSSavePanel};
use objc2_foundation::NSString;
use serde_json::json;
use tauri::{AppHandle, Manager, Wry};
use tauri_plugin_aitools::{session::LaunchResult, AitoolsState};

const FIXTURE: &str = "aitools-dialog-fixture";
const LABEL: &str = "plugin-aitools-dialog-fixture";
const DEADLINE: Duration = Duration::from_secs(8);

#[derive(Clone, Copy)]
enum Picker {
    Open,
    Save,
    Folder,
    Folders,
}

impl Picker {
    fn feature(self) -> &'static str {
        match self {
            Self::Open => "open",
            Self::Save => "save",
            Self::Folder => "folder",
            Self::Folders => "folders",
        }
    }

    fn title(self) -> &'static str {
        match self {
            Self::Open => "aitools fixture open",
            Self::Save => "aitools fixture save",
            Self::Folder => "aitools fixture folder",
            Self::Folders => "aitools fixture folders",
        }
    }

    fn directories(self) -> bool {
        matches!(self, Self::Folder | Self::Folders)
    }
}

pub fn ready(app: &AppHandle<Wry>) {
    let controller = app.clone();
    if let Err(error) = thread::Builder::new()
        .name("transient-dialog-fixture".into())
        .spawn(move || {
            let code = match exercise(&controller) {
                Ok(()) => 0,
                Err(err) => {
                    eprintln!("Native file dialog verification failed: {err:#}");
                    2
                }
            };
            controller.exit(code);
        })
    {
        eprintln!("Could not start native file dialog fixture: {error}");
        app.exit(2);
    }
}

fn exercise(app: &AppHandle<Wry>) -> anyhow::Result<()> {
    ensure!(app.get_webview_window("main").is_none());
    let state = app.state::<AitoolsState>();
    ensure!(
        state.mounts.get_root(FIXTURE).is_some(),
        "fixture not mounted"
    );
    for picker in [Picker::Open, Picker::Save, Picker::Folder, Picker::Folders] {
        let feature = picker.feature();
        let doc_id = format!("picker-{feature}");
        ensure!(
            state.storage.get_doc(FIXTURE, &doc_id)?.is_none(),
            "fixture profile is not fresh"
        );
        let started = Instant::now();
        let result = state.sessions.launch_item(
            feature,
            FIXTURE,
            &format!("fixture-dialog-{feature}"),
            None,
            Some(&format!("fixture-dialog-{feature}")),
            None,
        )?;
        ensure!(
            matches!(result, LaunchResult::OpenedWindow { ref window_label, .. } if window_label == LABEL)
        );
        until(
            || probe_panel(app, picker, false),
            "matching visible native panel not observed",
        )
        .with_context(|| format!("{feature} picker"))?;
        let visible_us = started.elapsed().as_micros();
        let canceled = Instant::now();
        ensure!(
            probe_panel(app, picker, true)?,
            "panel disappeared before cancel"
        );
        until(
            || {
                let Some(doc) = state.storage.get_doc(FIXTURE, &doc_id)? else {
                    return Ok(false);
                };
                ensure!(
                    doc.data == json!({"value": null}),
                    "guest did not receive a null cancel result"
                );
                Ok(true)
            },
            "guest did not report through its DB bridge after native cancel",
        )?;
        println!(
            "{}",
            json!({"event": "native_dialog_verified", "feature": feature,
                               "visible_us": visible_us, "cancel_us": canceled.elapsed().as_micros()})
        );
    }
    app.get_webview_window(LABEL)
        .context("guest missing")?
        .close()?;
    Ok(())
}

fn until(mut check: impl FnMut() -> anyhow::Result<bool>, message: &str) -> anyhow::Result<()> {
    let deadline = Instant::now() + DEADLINE;
    while Instant::now() < deadline {
        if check()? {
            return Ok(());
        }
        thread::sleep(Duration::from_millis(20));
    }
    bail!("{message}");
}

fn probe_panel(app: &AppHandle<Wry>, picker: Picker, cancel: bool) -> anyhow::Result<bool> {
    let (tx, rx) = mpsc::channel();
    app.run_on_main_thread(move || {
        let result = MainThreadMarker::new()
            .context("panel inspection must run on the main thread")
            .and_then(|mtm| inspect_panel(mtm, picker, cancel));
        let _ = tx.send(result);
    })?;
    rx.recv_timeout(Duration::from_secs(2))
        .context("AppKit main-thread callback did not respond")?
}

fn inspect_panel(mtm: MainThreadMarker, picker: Picker, cancel: bool) -> anyhow::Result<bool> {
    let app = NSApplication::sharedApplication(mtm);
    // rfd maps the supplied title to the panel message on macOS.
    let message = NSString::from_str(picker.title());
    let windows = app.windows();
    let panels = app
        .modalWindow()
        .into_iter()
        .chain(windows.iter().filter_map(|window| window.attachedSheet()));
    for candidate in panels {
        let Some(panel) = candidate.downcast_ref::<NSSavePanel>() else {
            continue;
        };
        let open = candidate.downcast_ref::<NSOpenPanel>();
        if !panel.isVisible() || !panel.message().isEqualToString(&message) {
            continue;
        }
        ensure!(
            open.is_none() == matches!(picker, Picker::Save),
            "wrong native panel class"
        );
        if let Some(open) = open {
            ensure!(
                open.canChooseDirectories() == picker.directories()
                    && open.canChooseFiles() != picker.directories()
                    && open.allowsMultipleSelection() == matches!(picker, Picker::Folders),
                "unexpected native mode for {}: files={}, directories={}, multi={}",
                picker.feature(),
                open.canChooseFiles(),
                open.canChooseDirectories(),
                open.allowsMultipleSelection(),
            );
        }
        // Use the same property rfd sets, not the fixture's requested options.
        #[allow(deprecated, reason = "inspect the same AppKit property rfd sets")]
        let file_types = panel.allowedFileTypes();
        let extension = match picker {
            Picker::Open => Some("png"),
            Picker::Save => Some("txt"),
            Picker::Folder | Picker::Folders => None,
        };
        let valid_types = match extension {
            Some(value) => file_types.is_some_and(|types| {
                types.count() == 1
                    && types
                        .firstObject()
                        .is_some_and(|item| item.isEqualToString(&NSString::from_str(value)))
            }),
            None => file_types.is_none_or(|types| types.count() == 0),
        };
        ensure!(
            valid_types,
            "unexpected native file types for {}",
            picker.feature()
        );
        if cancel {
            // SAFETY: This is the matching fixture panel in this process, on the
            // AppKit thread. Its cancel action accepts a nil sender.
            unsafe { panel.cancel(None) };
        }
        return Ok(true);
    }
    Ok(false)
}
