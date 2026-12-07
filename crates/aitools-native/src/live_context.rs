//! Pre-focus launcher context, independent of system clipboard provider implementations.

use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use tracing::info_span;
#[cfg(target_os = "macos")]
use tracing::Span;

use crate::context::ClipboardProvider;

const MAX_CLIPBOARD_CAPTURE_BYTES: usize = 64 * 1024;

/// Removable context chip attached when launcher promotes to Agent mode.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ContextChipKind {
    Selection,
    Clipboard,
    ActiveApp,
    ActivePath,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContextChip {
    pub kind: ContextChipKind,
    pub label: String,
    pub value: String,
}

/// Bounded snapshot captured prior to focusing the launcher window (`SPEC-001-R1`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PreFocusContext {
    pub selection: Option<String>,
    pub clipboard: Option<String>,
    pub active_app: Option<String>,
    pub active_path: Option<String>,
}

impl PreFocusContext {
    /// Converts populated context fields into removable UI/agent chips (`SPEC-007-R2`).
    pub fn to_chips(&self) -> Vec<ContextChip> {
        let mut chips = Vec::new();
        if let Some(sel) = &self.selection {
            chips.push(ContextChip {
                kind: ContextChipKind::Selection,
                label: "Selection".to_string(),
                value: sel.clone(),
            });
        }
        if let Some(clip) = &self.clipboard {
            chips.push(ContextChip {
                kind: ContextChipKind::Clipboard,
                label: "Clipboard".to_string(),
                value: clip.clone(),
            });
        }
        if let Some(app) = &self.active_app {
            chips.push(ContextChip {
                kind: ContextChipKind::ActiveApp,
                label: "Active App".to_string(),
                value: app.clone(),
            });
        }
        if let Some(path) = &self.active_path {
            chips.push(ContextChip {
                kind: ContextChipKind::ActivePath,
                label: "Active Path".to_string(),
                value: path.clone(),
            });
        }
        chips
    }
}

/// Snapshot of the frontmost application and focused window before launcher wake (`SPEC-016-R3`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActiveWindowSnapshot {
    /// Frontmost application display name.
    pub app_name: Option<String>,
    /// Frontmost application bundle identifier (e.g., `"com.apple.Terminal"`).
    pub bundle_id: Option<String>,
    /// Focused window title, when readable via OS accessibility.
    pub window_title: Option<String>,
    /// Active document path associated with the focused window, if any.
    pub active_path: Option<String>,
    /// Currently selected text in the focused control, if accessible without clobbering clipboard.
    pub selected_text: Option<String>,
}

/// Full live context payload captured on wake before focusing the launcher window (`SPEC-016-R3`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LivePreFocusContext {
    /// Correlation trace identifier.
    pub trace_id: String,
    /// Frontmost application display name.
    pub app_name: Option<String>,
    /// Frontmost application bundle identifier.
    pub bundle_id: Option<String>,
    /// Focused window title.
    pub window_title: Option<String>,
    /// Selected text captured prior to wake.
    pub selected_text: Option<String>,
    /// Plain-text clipboard preview captured prior to wake.
    pub clipboard_preview: Option<String>,
    /// Active filesystem path associated with the focused context.
    pub active_path: Option<String>,
    /// Optional image data URL or handle if the clipboard contains an image.
    pub image_handle: Option<String>,
    /// Unix epoch timestamp in milliseconds when captured.
    pub captured_at_ms: u64,
}

impl LivePreFocusContext {
    /// Converts populated context fields into removable UI/agent chips.
    #[must_use]
    pub fn to_chips(&self) -> Vec<ContextChip> {
        PreFocusContext {
            selection: self.selected_text.clone(),
            clipboard: self.clipboard_preview.clone(),
            active_app: self.app_name.clone(),
            active_path: self.active_path.clone(),
        }
        .to_chips()
    }
}

/// Captures the frontmost application, window title, active path, and selected text (`SPEC-016-R3`).
#[must_use]
pub fn capture_frontmost_snapshot() -> ActiveWindowSnapshot {
    snapshot_with_trace(None)
}

/// Captures pre-focus context inside a `pre_focus_capture` tracing span (`SPEC-000`).
pub fn capture_pre_focus_context(
    trace_id: &str,
    clipboard: &dyn ClipboardProvider,
    selection: Option<String>,
    active_app: Option<String>,
    active_path: Option<String>,
) -> PreFocusContext {
    let _span = info_span!("pre_focus_capture", trace_id = %trace_id, plugin_id = "").entered();
    let clip = clipboard
        .get_text()
        .ok()
        .flatten()
        .map(|s| truncate_utf8(&s, MAX_CLIPBOARD_CAPTURE_BYTES));

    PreFocusContext {
        selection: selection.map(|s| truncate_utf8(&s, MAX_CLIPBOARD_CAPTURE_BYTES)),
        clipboard: clip,
        active_app,
        active_path,
    }
}

/// Captures live desktop context (frontmost app, AX selection when trusted, clipboard) before focusing (`SPEC-016-R3`).
pub fn capture_live_pre_focus_context(
    trace_id: &str,
    clipboard: &dyn ClipboardProvider,
) -> LivePreFocusContext {
    capture_live(trace_id, clipboard, || snapshot_with_trace(Some(trace_id)))
}

fn capture_live(
    trace_id: &str,
    clipboard: &dyn ClipboardProvider,
    frontmost: impl FnOnce() -> ActiveWindowSnapshot,
) -> LivePreFocusContext {
    let _span = info_span!("pre_focus_capture", trace_id = %trace_id, plugin_id = "").entered();
    let read_clipboard = || {
        tracing::trace_span!("wake_clipboard_text", trace_id = %trace_id, plugin_id = "")
            .in_scope(|| clipboard.get_text().ok().flatten())
            .map(|s| truncate_utf8(&s, MAX_CLIPBOARD_CAPTURE_BYTES))
    };
    #[cfg(target_os = "macos")]
    let (front, clipboard_preview) = collect_mac_wake_context(frontmost, read_clipboard);
    #[cfg(not(target_os = "macos"))]
    let (front, clipboard_preview) = (frontmost(), read_clipboard());
    let captured_at_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX));

    LivePreFocusContext {
        trace_id: trace_id.to_string(),
        app_name: front.app_name,
        bundle_id: front.bundle_id,
        window_title: front.window_title,
        selected_text: front
            .selected_text
            .map(|s| truncate_utf8(&s, MAX_CLIPBOARD_CAPTURE_BYTES)),
        clipboard_preview,
        active_path: front.active_path,
        image_handle: None,
        captured_at_ms,
    }
}

#[cfg(target_os = "macos")]
fn collect_mac_wake_context(
    frontmost: impl FnOnce() -> ActiveWindowSnapshot,
    read_clipboard: impl Fn() -> Option<String> + Sync,
) -> (ActiveWindowSnapshot, Option<String>) {
    // Leave the PID-bound NSWorkspace/AX lookup on its original thread. No
    // clipboard read remains in flight when this call returns to the window host.
    let dispatcher = tracing::dispatcher::get_default(Clone::clone);
    let parent = Span::current();
    std::thread::scope(|scope| {
        let read_clipboard = &read_clipboard;
        let worker = std::thread::Builder::new().spawn_scoped(scope, move || {
            tracing::dispatcher::with_default(&dispatcher, || parent.in_scope(read_clipboard))
        });
        let front = frontmost();
        let preview = match worker {
            Ok(worker) => worker
                .join()
                .unwrap_or_else(|panic| std::panic::resume_unwind(panic)),
            Err(_) => read_clipboard(),
        };
        (front, preview)
    })
}

fn snapshot_with_trace(trace_id: Option<&str>) -> ActiveWindowSnapshot {
    #[cfg(target_os = "macos")]
    {
        macos_capture_frontmost_snapshot(trace_id)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = trace_id;
        ActiveWindowSnapshot::default()
    }
}

#[cfg(target_os = "macos")]
struct FrontmostApplication {
    pid: i32,
    app_name: Option<String>,
    bundle_id: Option<String>,
}

#[cfg(target_os = "macos")]
fn macos_capture_frontmost_snapshot(trace_id: Option<&str>) -> ActiveWindowSnapshot {
    use objc2_app_kit::NSWorkspace;

    use crate::macos_ax_snapshot::{enrich_snapshot, SnapshotPurpose};

    let purpose = if trace_id.is_some() {
        SnapshotPurpose::LauncherWake
    } else {
        SnapshotPurpose::DirectQuery
    };
    capture_app_snapshot(
        trace_id,
        || {
            objc2::rc::autoreleasepool(|_| {
                let app = NSWorkspace::sharedWorkspace().frontmostApplication()?;
                Some(FrontmostApplication {
                    pid: app.processIdentifier(),
                    app_name: app.localizedName().map(|name| name.to_string()),
                    bundle_id: app.bundleIdentifier().map(|id| id.to_string()),
                })
            })
        },
        |pid, snapshot| enrich_snapshot(pid, snapshot, purpose),
    )
}

#[cfg(target_os = "macos")]
fn capture_app_snapshot(
    trace_id: Option<&str>,
    lookup: impl FnOnce() -> Option<FrontmostApplication>,
    enrich: impl FnOnce(i32, &mut ActiveWindowSnapshot),
) -> ActiveWindowSnapshot {
    let front = trace_id
        .map_or_else(Span::none, |trace_id| {
            tracing::trace_span!("wake_frontmost_lookup", trace_id, plugin_id = "")
        })
        .in_scope(lookup);
    snapshot_from_app(front, |pid, snapshot| {
        trace_id
            .map_or_else(Span::none, |trace_id| {
                tracing::trace_span!("wake_ax_snapshot", trace_id, plugin_id = "")
            })
            .in_scope(|| enrich(pid, snapshot));
    })
}

#[cfg(target_os = "macos")]
fn snapshot_from_app(
    front: Option<FrontmostApplication>,
    enrich: impl FnOnce(i32, &mut ActiveWindowSnapshot),
) -> ActiveWindowSnapshot {
    let Some(front) = front else {
        return ActiveWindowSnapshot::default();
    };
    if front.pid <= 0 || front.bundle_id.as_deref() == Some("dev.aitools.desktop") {
        return ActiveWindowSnapshot::default();
    }
    let mut snapshot = ActiveWindowSnapshot {
        app_name: front.app_name,
        bundle_id: front.bundle_id,
        ..Default::default()
    };
    enrich(front.pid, &mut snapshot);
    snapshot
}

fn truncate_utf8(input: &str, max_bytes: usize) -> String {
    if input.len() <= max_bytes {
        return input.to_string();
    }
    let mut end = max_bytes;
    while end > 0 && !input.is_char_boundary(end) {
        end -= 1;
    }
    input[..end].to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::context::MemoryClipboard;

    #[cfg(target_os = "macos")]
    #[test]
    fn spec_016_r3a_ax_queries_stay_bound_to_the_original_frontmost_app() {
        let original = FrontmostApplication {
            pid: 42,
            app_name: Some("Original".into()),
            bundle_id: Some("dev.test.original".into()),
        };
        let snapshot = snapshot_from_app(Some(original), |pid, snapshot| {
            assert_eq!(pid, 42, "query the PID captured with the app identity");
            snapshot.selected_text = Some("original selection".into());
        });
        assert_eq!(snapshot.bundle_id.as_deref(), Some("dev.test.original"));
        assert_eq!(
            snapshot.selected_text.as_deref(),
            Some("original selection")
        );

        let host = FrontmostApplication {
            pid: 43,
            app_name: Some("aitools".into()),
            bundle_id: Some("dev.aitools.desktop".into()),
        };
        for app in [Some(host), None] {
            assert_eq!(
                snapshot_from_app(app, |_, _| panic!("must not query AX")),
                ActiveWindowSnapshot::default(),
            );
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn spec_016_r3d_wake_reads_clipboard_before_ax_capture_returns() {
        use std::{sync::mpsc, time::Duration};

        struct WakeClipboard(mpsc::Sender<std::thread::ThreadId>);
        impl ClipboardProvider for WakeClipboard {
            fn get_text(&self) -> crate::Result<Option<String>> {
                self.0.send(std::thread::current().id()).unwrap();
                Ok(Some("clipboard fixture".into()))
            }

            fn set_text(&self, _: &str) -> crate::Result<()> {
                panic!("wake must not write the clipboard")
            }
        }

        let (sent, received) = mpsc::channel();
        let caller = std::thread::current().id();
        let capture = capture_live("fixture-concurrent", &WakeClipboard(sent), || {
            assert_eq!(std::thread::current().id(), caller);
            let clip_thread = received
                .recv_timeout(Duration::from_secs(1))
                .expect("clipboard read must make progress while AX is in flight");
            assert_ne!(clip_thread, caller);
            ActiveWindowSnapshot {
                selected_text: Some("selection fixture".into()),
                ..Default::default()
            }
        });
        assert_eq!(capture.selected_text.as_deref(), Some("selection fixture"));
        assert_eq!(
            capture.clipboard_preview.as_deref(),
            Some("clipboard fixture")
        );
    }

    #[test]
    fn spec_010_r1a_records_unbudgeted_wake_phases_without_content() {
        const CHILD: &str = "AITOOLS_NATIVE_WAKE_PHASE_TEST_CHILD";
        const FILTER: &str = "info,aitools_native::live_context=trace";
        const TEST: &str =
            "live_context::tests::spec_010_r1a_records_unbudgeted_wake_phases_without_content";
        if std::env::var_os(CHILD).is_none() {
            // Isolate this TRACE opt-in contract from the caller's RUST_LOG and
            // other tests' subscriber state without changing their environment.
            let capture = tempfile::NamedTempFile::new().unwrap();
            let mut child = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", TEST, "--nocapture"])
                .env(CHILD, "r1a")
                .env("RUST_LOG", FILTER)
                .stdout(capture.as_file().try_clone().unwrap())
                .stderr(capture.as_file().try_clone().unwrap())
                .spawn()
                .unwrap();
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
            let status = loop {
                if let Some(status) = child.try_wait().unwrap() {
                    break status;
                }
                if std::time::Instant::now() >= deadline {
                    child.kill().unwrap();
                    child.wait().unwrap();
                    panic!("isolated wake-phase test exceeded 10 seconds");
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            };
            assert!(capture.as_file().metadata().unwrap().len() <= 64 * 1024);
            let output = std::fs::read_to_string(capture.path()).unwrap();
            assert!(
                status.success(),
                "isolated wake-phase test failed: {output}"
            );
            assert!(output.contains("test result: ok. 1 passed;"), "{output}");
            return;
        }
        assert_eq!(std::env::var(CHILD).unwrap(), "r1a");
        let logs = tempfile::tempdir().unwrap();
        let mut config = aitools_telemetry::TelemetryConfig::new(logs.path());
        config.install_panic_hook = false;
        config.default_filter = FILTER.into();
        let telemetry = aitools_telemetry::init(config).unwrap();
        let trace_id = "spec-016-r3a-wake";
        let clipboard = MemoryClipboard::with_text("never log this fixture clipboard value");
        let captured = capture_live(trace_id, &clipboard, || {
            #[cfg(target_os = "macos")]
            return capture_app_snapshot(
                Some(trace_id),
                || {
                    Some(FrontmostApplication {
                        pid: 42,
                        app_name: Some("Synthetic".into()),
                        bundle_id: Some("dev.test.fixture".into()),
                    })
                },
                |_, snapshot| {
                    snapshot.selected_text = Some("never log this synthetic selection".into())
                },
            );
            #[cfg(not(target_os = "macos"))]
            ActiveWindowSnapshot::default()
        });
        assert_eq!(
            captured.clipboard_preview.as_deref(),
            Some("never log this fixture clipboard value"),
        );

        let records = telemetry.query_records(&Default::default()).unwrap();
        let find = |span| {
            records.iter().find(|entry| {
                entry.trace_id.as_deref() == Some(trace_id) && entry.span.as_deref() == Some(span)
            })
        };
        let phases = [
            "wake_clipboard_text",
            #[cfg(target_os = "macos")]
            "wake_frontmost_lookup",
            #[cfg(target_os = "macos")]
            "wake_ax_snapshot",
        ];
        for span in phases {
            let entry = find(span).unwrap_or_else(|| panic!("missing span {span}"));
            assert_eq!(entry.plugin_id.as_deref(), Some(""));
            assert!(entry.duration_us.is_some());
            assert_eq!(entry.level, "DEBUG");
            assert!(!entry.perf_anomaly);
            assert!(entry.fields.is_empty());
            assert!(!entry.msg.contains("never log"));
        }
    }
}
