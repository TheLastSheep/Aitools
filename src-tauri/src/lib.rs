//! `aitools-desktop` — Tauri v2 host shell (`SPEC-001`, `SPEC-006`, `SPEC-014`, `SPEC-016`).

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use aitools_ai::context_fusion::{suggest_zero_query_actions, ContextEnvelope, QuickAgentAction};
use aitools_native::app_catalog::AppCatalog;
use aitools_native::context::{
    capture_live_pre_focus_context, ClipboardProvider, ContextChip, SystemClipboard,
};
use serde::Serialize;
use tauri::{AppHandle, Manager, Runtime};
use tauri_plugin_aitools::{ensure_host_webview, AitoolsState};
use tracing::info_span;

mod desktop_runtime;
mod full_launcher;
mod launcher_focus;
mod wake_channel;

pub use desktop_runtime::{run, run_full_launcher};
#[cfg(all(target_os = "macos", feature = "transient-host-experiment"))]
pub use desktop_runtime::{run_transient_companion_host, run_transient_host};

static WAKE_SEQ: AtomicU64 = AtomicU64::new(0);
static INITIAL_WAKE_POSITIONED: AtomicBool = AtomicBool::new(false);

/// Canonical main launcher window width in logical DIP (`SPEC-017-R1`).
pub const MAIN_WINDOW_WIDTH: f64 = 800.0;
/// Compact idle main launcher window height in logical DIP (`SPEC-017-R1`).
pub const MAIN_WINDOW_MIN_HEIGHT: f64 = 58.0;
/// Maximum expanded main launcher window height in logical DIP (`SPEC-017-R1`).
pub const MAIN_WINDOW_MAX_HEIGHT: f64 = 594.0;

/// Clamps requested main launcher logical height to `58.0..=594.0` (`SPEC-016-R3`, `SPEC-017-R1`).
#[must_use]
pub fn clamp_main_window_height(height: f64) -> f64 {
    if height.is_finite() {
        height.clamp(MAIN_WINDOW_MIN_HEIGHT, MAIN_WINDOW_MAX_HEIGHT)
    } else {
        MAIN_WINDOW_MIN_HEIGHT
    }
}

/// Computes the initial wake top-left physical `(x, y)` coordinate centered horizontally and
/// positioned ~`18%` down the active monitor height (`SPEC-016-R3`).
#[must_use]
pub fn compute_wake_window_origin(
    mon_x: i32,
    mon_y: i32,
    mon_w: u32,
    mon_h: u32,
    scale_factor: f64,
) -> (i32, i32) {
    let scale = if scale_factor.is_finite() && scale_factor > 0.0 {
        scale_factor
    } else {
        1.0
    };
    let win_w_phys = (MAIN_WINDOW_WIDTH * scale).round() as i32;
    let mon_w_i32 = i32::try_from(mon_w).unwrap_or(i32::MAX);
    let x = mon_x + ((mon_w_i32 - win_w_phys) / 2).max(0);
    let y_offset = (f64::from(mon_h) * 0.18).round() as i32;
    let y = mon_y + y_offset.max(0);
    (x, y)
}

fn position_main_window_for_wake<R: Runtime>(win: &tauri::WebviewWindow<R>) {
    let monitor = win
        .current_monitor()
        .ok()
        .flatten()
        .or_else(|| win.primary_monitor().ok().flatten());
    if let Some(mon) = monitor {
        let pos = mon.position();
        let size = mon.size();
        let scale = mon.scale_factor();
        let (x, y) = compute_wake_window_origin(pos.x, pos.y, size.width, size.height, scale);
        let _ = win.set_position(tauri::Position::Physical(tauri::PhysicalPosition::new(
            x, y,
        )));
    }
}

/// Payload streamed to the frontend over `tauri::ipc::Channel` on global wake (`SPEC-006-R4`).
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WakePayload {
    /// Correlation trace identifier for the wake event.
    pub trace_id: String,
    /// Pre-focus context chips captured before focusing the main window.
    pub chips: Vec<ContextChip>,
    /// Zero-query agent action suggestions derived from the captured context.
    pub suggestions: Vec<QuickAgentAction>,
}

/// Startup indexing counts reported after loading bundled plugins, user ZTools directory, and OS apps.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StartupIndexSummary {
    /// Number of desktop applications registered from [`AppCatalog`].
    pub apps_indexed: usize,
    /// Total number of plugins indexed from built-in and user ZTools directories.
    pub plugins_indexed: usize,
    /// Total searchable features indexed across plugins.
    pub plugin_features_indexed: usize,
}

#[tauri::command]
fn hide_main_window<R: Runtime>(
    app: AppHandle<R>,
    webview: tauri::Webview<R>,
) -> Result<(), String> {
    ensure_host_webview(webview.label())?;
    if let Some(win) = app.get_webview_window("main") {
        win.hide().map_err(|e| e.to_string())?;
    }
    Ok(())
}

#[tauri::command]
fn set_focus_hide_suppressed<R: Runtime>(
    suppressed: bool,
    webview: tauri::Webview<R>,
    state: tauri::State<'_, AitoolsState>,
) -> Result<(), String> {
    ensure_host_webview(webview.label())?;
    state.set_focus_hide_suppressed(suppressed);
    Ok(())
}

#[tauri::command]
fn resize_main_window<R: Runtime>(
    height: f64,
    app: AppHandle<R>,
    webview: tauri::Webview<R>,
) -> Result<(), String> {
    ensure_host_webview(webview.label())?;
    let clamped = clamp_main_window_height(height);
    if let Some(win) = app.get_webview_window("main") {
        let anchor_pos = win.outer_position().ok();
        win.set_size(tauri::Size::Logical(tauri::LogicalSize::new(
            MAIN_WINDOW_WIDTH,
            clamped,
        )))
        .map_err(|e| e.to_string())?;
        if let Some(pos) = anchor_pos {
            let _ = win.set_position(pos);
        }
    }
    Ok(())
}

/// Resolves the bundled `plugins/builtin` root from resource paths or dev workspace fallback (`SPEC-016-R1`).
#[must_use]
pub fn resolve_builtin_plugins_dir(resource_dir: Option<&Path>) -> Option<PathBuf> {
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Some(res) = resource_dir {
        candidates.push(res.join("plugins").join("builtin"));
        candidates.push(res.join("_up_").join("plugins").join("builtin"));
    }
    candidates.push(
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("plugins")
            .join("builtin"),
    );
    if let Ok(cwd) = std::env::current_dir() {
        candidates.push(cwd.join("plugins").join("builtin"));
    }
    candidates.into_iter().find(|p| p.is_dir())
}

/// Populates [`AitoolsState`] from `plugins/builtin/*`, optional `~/.aitools/plugins/ztools`, and [`AppCatalog`] (`SPEC-016-R1`).
pub fn index_startup_sources(
    state: &AitoolsState,
    builtin_dir: Option<&Path>,
    ztools_dir: Option<&Path>,
) -> StartupIndexSummary {
    let mut summary = StartupIndexSummary::default();
    if let Some(dir) = builtin_dir.filter(|d| d.is_dir()) {
        let res = state.sessions.sync_builtin_plugins_directory(dir);
        summary.plugins_indexed += res.indexed_plugins;
        summary.plugin_features_indexed += res.indexed_features;
    }
    if let Some(dir) = ztools_dir.filter(|d| d.is_dir()) {
        let res = state.sessions.sync_plugins_directory(dir);
        summary.plugins_indexed += res.indexed_plugins;
        summary.plugin_features_indexed += res.indexed_features;
    }
    if let Ok(mut catalog) = AppCatalog::default_platform() {
        if let Ok(apps) = catalog.snapshot(std::time::Instant::now()) {
            summary.apps_indexed = apps.len();
            let _ = state.sessions.register_apps(apps.to_vec());
        }
    }
    summary
}

/// Captures live frontmost app/selection/clipboard context before focusing the launcher (`SPEC-016-R3`).
#[must_use]
pub fn capture_wake_context(
    trace_id: &str,
    clipboard: &dyn ClipboardProvider,
    state: Option<&AitoolsState>,
) -> (WakePayload, ContextEnvelope) {
    let ctx = capture_live_pre_focus_context(trace_id, clipboard);
    let chips = ctx.to_chips();
    let envelope = ContextEnvelope {
        trace_id: trace_id.to_string(),
        app_name: ctx.app_name,
        bundle_id: ctx.bundle_id,
        window_title: ctx.window_title,
        selected_text: ctx.selected_text,
        clipboard_preview: ctx.clipboard_preview,
        active_path: ctx.active_path,
        image_handle: ctx.image_handle,
        captured_at_ms: Some(ctx.captured_at_ms),
    };
    let suggestions = suggest_zero_query_actions(&envelope);
    if let Some(st) = state {
        if let Ok(mut guard) = st.latest_context.lock() {
            *guard = Some(envelope.clone());
        }
    }
    let payload = WakePayload {
        trace_id: trace_id.to_string(),
        chips,
        suggestions,
    };
    (payload, envelope)
}

/// Returns `true` when `main` focus loss should hide the launcher window (`SPEC-016-R3`).
#[must_use]
pub fn should_auto_hide_on_focus_loss(state: Option<&AitoolsState>) -> bool {
    !state.is_some_and(AitoolsState::is_focus_hide_suppressed)
}

fn handle_wake_hotkey<R: Runtime>(app: &AppHandle<R>) {
    let seq = WAKE_SEQ.fetch_add(1, Ordering::Relaxed) + 1;
    let trace_id = format!("wake-{seq}");
    let _span = info_span!("wake_to_paint", trace_id = %trace_id, plugin_id = "").entered();

    // SPEC-006-R4 / SPEC-016-R3: capture live frontmost context before focusing main window.
    let clipboard = SystemClipboard;
    let state_ref = app.try_state::<AitoolsState>();
    let (payload, _env) = capture_wake_context(&trace_id, &clipboard, state_ref.as_deref());

    if let Some(win) = app.get_webview_window("main") {
        if !INITIAL_WAKE_POSITIONED.swap(true, Ordering::Relaxed) {
            position_main_window_for_wake(&win);
        }
        launcher_focus::present_launcher(&win);
    }

    if let Some(channel) = app.try_state::<wake_channel::WakeChannel>() {
        channel.publish(payload);
    }
}

/// Static window configuration used when lazily constructing the standalone DSH window (`SPEC-016-R3`, `SPEC-017-R1`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DshWindowSpec {
    /// Window label (`"dsh"`).
    pub label: &'static str,
    /// Frontend hash route (`"/#dsh"`).
    pub route: &'static str,
    /// Window title.
    pub title: &'static str,
    /// Logical width in DIP.
    pub width: f64,
    /// Logical height in DIP.
    pub height: f64,
}

/// Returns the lazy DSH window creation specification (`960x640` at `/#dsh`).
#[must_use]
pub const fn dsh_window_spec() -> DshWindowSpec {
    DshWindowSpec {
        label: "dsh",
        route: "/#dsh",
        title: "aitools Developer & Diagnostic Harness",
        width: 960.0,
        height: 640.0,
    }
}

/// Shows and focuses `"dsh"` if already constructed, or lazily creates it on demand (`SPEC-016-R3`, `SPEC-017-R1`).
pub fn open_or_focus_dsh_window<R: Runtime>(app: &AppHandle<R>) {
    let spec = dsh_window_spec();
    if let Some(win) = app.get_webview_window(spec.label) {
        let _ = win.show();
        let _ = win.unminimize();
        let _ = win.set_focus();
        return;
    }
    match tauri::WebviewWindowBuilder::new(
        app,
        spec.label,
        tauri::WebviewUrl::App(spec.route.into()),
    )
    .title(spec.title)
    .inner_size(spec.width, spec.height)
    .center()
    .build()
    {
        Ok(win) => {
            let _ = win.show();
            let _ = win.set_focus();
        }
        Err(err) => {
            tracing::warn!(error = %err, "failed to lazily construct dsh window");
        }
    }
}

#[cfg(test)]
#[path = "desktop_tests.rs"]
mod tests;
