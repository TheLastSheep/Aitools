//! Plugin windows and initial WebView entry delivery.

mod entries;

use std::sync::Arc;

use aitools_js_bridge::{build_initialization_script_with_preload_props, ExportedWindowProp};
use serde_json::Value;
use tauri::{
    webview::PageLoadEvent, AppHandle, Manager, Runtime, Url, WebviewUrl, WebviewWindow,
    WebviewWindowBuilder, WindowEvent,
};

use crate::{PluginError, Result};

use self::entries::{EntryOrigin, PluginEntries, WindowEntries};

#[cfg(feature = "hidden-window-fixture")]
struct HiddenPluginWindowFixture;

/// Suppress guest presentation in an isolated runtime verification process.
/// This is not a renderer command or a plugin-controlled setting.
#[cfg(feature = "hidden-window-fixture")]
#[doc(hidden)]
pub fn hide_plugin_windows_for_fixture<R: Runtime>(app: &AppHandle<R>) {
    app.manage(HiddenPluginWindowFixture);
}

fn presents_plugin_windows<R: Runtime>(_app: &AppHandle<R>) -> bool {
    #[cfg(feature = "hidden-window-fixture")]
    if _app.try_state::<HiddenPluginWindowFixture>().is_some() {
        return false;
    }
    true
}

pub(crate) fn present_plugin_window<R: Runtime>(app: &AppHandle<R>, window: &WebviewWindow<R>) {
    if presents_plugin_windows(app) {
        let _ = window.show();
        let _ = window.set_focus();
    }
}

pub(crate) fn parse_plugin_url(plugin_id: &str, entry_path: &str) -> Result<Url> {
    if plugin_id.is_empty()
        || !plugin_id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
    {
        return Err(PluginError::InvalidPluginUrl {
            url: format!("aitools-plugin://{plugin_id}"),
            reason: "plugin id must be non-empty ASCII alphanumeric, '-', '_', or '.'".to_string(),
        });
    }
    let raw_url = format!(
        "aitools-plugin://{plugin_id}/{}",
        entry_path.trim_start_matches('/')
    );
    raw_url
        .parse()
        .map_err(|err| PluginError::InvalidPluginUrl {
            url: raw_url,
            reason: format!("{err}"),
        })
}

/// Origin of the local `aitools-plugin://<plugin_id>/` page as its document reports it.
pub(crate) fn local_page_origin(plugin_id: &str) -> Result<String> {
    EntryOrigin::of(&WebviewUrl::CustomProtocol(parse_plugin_url(
        plugin_id, "",
    )?))
}

/// Opens (or keeps) the plugin page hidden and unfocused with no entry action (`SPEC-015-R8a`).
pub(crate) fn open_hidden_plugin_window<R: Runtime>(
    app: &AppHandle<R>,
    plugin_id: &str,
    entry_path: &str,
    title: &str,
    width: f64,
    height: f64,
    exported_props: &[ExportedWindowProp],
) -> Result<()> {
    let window = PluginWindowRequest {
        plugin_id,
        entry_path,
        title,
        width,
        height,
        exported_props,
    };
    open_window(app, &window, None, false).map(|_| ())
}

struct PluginWindowRequest<'a> {
    plugin_id: &'a str,
    entry_path: &'a str,
    title: &'a str,
    width: f64,
    height: f64,
    exported_props: &'a [ExportedWindowProp],
}

/// Builds a sandboxed child plugin window with deterministic pre-navigation script injection (`INV-SEC-02`).
///
/// # Errors
///
/// Returns [`PluginError::InvalidPluginUrl`] if `plugin_id` or `entry_path` does not form a valid
/// `aitools-plugin://` URL, or [`PluginError::Tauri`] if creating the webview window fails.
pub fn build_plugin_window<R: Runtime>(
    app: &AppHandle<R>,
    plugin_id: &str,
    entry_path: &str,
    title: &str,
    width: f64,
    height: f64,
) -> Result<WebviewWindow<R>> {
    build_plugin_window_with_props(app, plugin_id, entry_path, title, width, height, &[])
}

/// Builds (or returns) a sandboxed child plugin window injecting both triple-global shim and
/// preload `window.<prop>` RPC stubs (`INV-SEC-02`, `SPEC-015-R4`).
///
/// # Errors
///
/// Returns [`PluginError::InvalidPluginUrl`] if `plugin_id` or `entry_path` fails validation,
/// or [`PluginError::Tauri`] if building the window fails.
pub fn build_plugin_window_with_props<R: Runtime>(
    app: &AppHandle<R>,
    plugin_id: &str,
    entry_path: &str,
    title: &str,
    width: f64,
    height: f64,
    exported_props: &[ExportedWindowProp],
) -> Result<WebviewWindow<R>> {
    open_plugin_window(
        app,
        plugin_id,
        entry_path,
        title,
        width,
        height,
        exported_props,
        None,
    )
}

#[expect(
    clippy::too_many_arguments,
    reason = "Preserves the public window builder API while adding the internal initial action"
)]
pub(crate) fn open_plugin_window<R: Runtime>(
    app: &AppHandle<R>,
    plugin_id: &str,
    entry_path: &str,
    title: &str,
    width: f64,
    height: f64,
    exported_props: &[ExportedWindowProp],
    initial_action: Option<Value>,
) -> Result<WebviewWindow<R>> {
    let window = PluginWindowRequest {
        plugin_id,
        entry_path,
        title,
        width,
        height,
        exported_props,
    };
    open_window(app, &window, initial_action, true)
}

fn open_window<R: Runtime>(
    app: &AppHandle<R>,
    window: &PluginWindowRequest<'_>,
    initial_action: Option<Value>,
    show: bool,
) -> Result<WebviewWindow<R>> {
    let &PluginWindowRequest {
        plugin_id,
        entry_path,
        title,
        width,
        height,
        exported_props,
    } = window;
    let presents = show && presents_plugin_windows(app);
    let label = format!("plugin-{plugin_id}");
    let windows = WindowEntries::managed(app);
    // Read the queue first: a stale queue will be retired, whereas looking it
    // up after acquiring a WebView can pair that old handle with its replacement.
    let existing_entries = windows.get(&label)?;
    if let Some(existing) = app.get_webview_window(&label) {
        if let Some(action) = initial_action {
            let state = existing_entries.ok_or_else(|| {
                PluginError::HostWindow("Plugin window has no entry queue".into())
            })?;
            state.enqueue(action)?;
            state.schedule_delivery(&existing)?;
        }
        if show {
            present_plugin_window(app, &existing);
        }
        return Ok(existing);
    }

    let url = if entry_path.starts_with("http://") || entry_path.starts_with("https://") {
        let parsed: Url = entry_path
            .parse()
            .map_err(|err| PluginError::InvalidPluginUrl {
                url: entry_path.to_string(),
                reason: format!("{err}"),
            })?;
        WebviewUrl::External(parsed)
    } else {
        WebviewUrl::CustomProtocol(parse_plugin_url(plugin_id, entry_path)?)
    };
    let init_script = build_initialization_script_with_preload_props(plugin_id, exported_props);

    let state = Arc::new(PluginEntries::new(&url, initial_action)?);
    windows.reserve(&label, &state)?;
    let on_load = Arc::clone(&state);
    let builder = WebviewWindowBuilder::new(app, &label, url);
    let builder = if presents {
        builder
    } else {
        builder.visible(false).focused(false)
    };
    let result = builder
        .title(title)
        .inner_size(width, height)
        .initialization_script(&init_script)
        .on_page_load(move |window, page| match page.event() {
            PageLoadEvent::Started => on_load.page_started(),
            PageLoadEvent::Finished => {
                let dropped = on_load.page_finished(page.url());
                if dropped != 0 {
                    tracing::warn!(plugin_id = window.label(), dropped, "discarded entries at an untrusted origin");
                }
                if let Err(error) = on_load.schedule_delivery(&window) {
                    tracing::warn!(plugin_id = window.label(), %error, "failed to schedule plugin entry delivery");
                }
            }
        })
        .build();
    let window = match result {
        Ok(window) => window,
        Err(error) => {
            windows.retire(&label, &state);
            return Err(error.into());
        }
    };
    window.on_window_event(move |event| {
        if matches!(event, WindowEvent::Destroyed) {
            windows.retire(&label, &state);
        }
    });
    Ok(window)
}
