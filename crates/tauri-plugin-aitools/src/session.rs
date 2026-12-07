//! Plugin runtime session orchestration, host bridge handlers, and desktop dispatch (`SPEC-015` v2.0, `SPEC-016`).

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock, RwLock, Weak};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::lazy_wasm_host::LazyWasmHost;
use aitools_ai::broker::{ApiKeyProvider, ModelBroker};
use aitools_ai::launcher::LauncherHit;
use aitools_core::{
    current_ztools_platform, Cmd, Feature, FeatureEntry, FeatureSearchIndex, LoadedPlugin,
    PluginRuntimeTier, StorageEngine,
};
use aitools_js_bridge::{
    ExportedWindowProp, HostBridgeHandler, JsBridgeError, ListItem, ListPushSink,
    PreloadCapabilities, PreloadExecutionMode, PreloadLoadInfo, PreloadRuntime, PreloadTier,
};
use aitools_native::app_catalog::LauncherApp;
use aitools_native::context::{ClipboardProvider, SystemClipboard};
use aitools_native::secrets::{KeyringSecretStore, SecretStore};
use aitools_telemetry::TelemetryHandle;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tracing::warn;

use crate::protocols::{FaultInjectionConfig, PluginMountRegistry};

pub(crate) const DEFAULT_HTTP_TIMEOUT_SECS: u64 = 30;
pub(crate) const MAX_CLIPBOARD_HISTORY: usize = 200;

/// Shared single-runtime Tokio handle for bridging synchronous host traits (`http_op`, `ai_op`) to async `reqwest`.
static SYNC_TOKIO_RT: OnceLock<std::result::Result<tokio::runtime::Runtime, String>> =
    OnceLock::new();

pub(crate) fn block_on_async<F, T>(fut: F) -> std::result::Result<T, String>
where
    F: std::future::Future<Output = T> + Send,
    T: Send,
{
    let rt_res = SYNC_TOKIO_RT.get_or_init(|| {
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .map_err(|e| format!("failed to build sync async bridge runtime: {e}"))
    });
    let rt = rt_res.as_ref().map_err(Clone::clone)?;

    if tokio::runtime::Handle::try_current().is_ok() {
        std::thread::scope(|s| {
            s.spawn(|| rt.block_on(fut))
                .join()
                .map_err(|_| "async bridge thread panicked".to_string())
        })
    } else {
        Ok(rt.block_on(fut))
    }
}

/// Errors mapped to HTTP status codes in `aitools-sync://` or Tauri command strings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyncOpError {
    /// HTTP status code (`400`, `403`, `404`, `409`, `413`, `500`, `501`).
    pub status: u16,
    /// Optional structured machine-readable error code (e.g. `"conflict"`).
    pub name: Option<String>,
    /// Optional SPEC pointer that explains why the answer is unavailable or denied.
    pub spec: Option<&'static str>,
    /// Optional machine-readable denial reason (`unknown_op`, `unknown_plugin`, `not_implemented`).
    pub reason: Option<&'static str>,
    /// Human-readable error explanation.
    pub message: String,
}

impl SyncOpError {
    pub(crate) fn new(status: u16, message: impl Into<String>) -> Self {
        Self {
            status,
            name: None,
            spec: None,
            reason: None,
            message: message.into(),
        }
    }

    pub(crate) fn forbidden(message: impl Into<String>) -> Self {
        Self::new(403, message)
    }

    /// Builds the one structured answer used for every known-but-unimplemented capability
    /// (`SPEC-016-R4b`). The message carries the SPEC pointer as text as well, so a plugin that only
    /// reads `error.message` still learns where to look.
    pub(crate) fn capability_unavailable(
        op: impl AsRef<str>,
        spec: &'static str,
        detail: impl AsRef<str>,
    ) -> Self {
        let op = op.as_ref();
        Self {
            status: 501,
            name: Some("capability_unavailable".to_string()),
            spec: Some(spec),
            reason: Some("not_implemented"),
            message: format!(
                "{op} is not implemented by this host: {} (spec: {spec})",
                detail.as_ref()
            ),
        }
    }

    /// Builds the unified permission denial (`SPEC-016-R4a` / `SPEC-016-R4b`). Unknown ops and unknown
    /// plugins share this exact shape; only `reason` and the detail differ.
    pub(crate) fn permission_denied(reason: &'static str, detail: impl AsRef<str>) -> Self {
        Self {
            status: 403,
            name: Some("permission_denied".to_string()),
            spec: Some("SPEC-016-R4a"),
            reason: Some(reason),
            message: format!(
                "permission denied (403): {} (reason: {reason}; spec: SPEC-016-R4a)",
                detail.as_ref()
            ),
        }
    }

    pub(crate) fn bad_request(message: impl Into<String>) -> Self {
        Self::new(400, message)
    }

    pub(crate) fn not_found(message: impl Into<String>) -> Self {
        Self::new(404, message)
    }
}

impl std::fmt::Display for SyncOpError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for SyncOpError {}

impl From<crate::PluginError> for SyncOpError {
    fn from(err: crate::PluginError) -> Self {
        let status = match &err {
            crate::PluginError::InvalidInput(_) | crate::PluginError::InvalidPluginUrl { .. } => {
                400
            }
            crate::PluginError::NotFound(_) => 404,
            crate::PluginError::Core(aitools_core::AitoolsError::Forbidden(_)) => 403,
            crate::PluginError::Core(aitools_core::AitoolsError::BudgetExceeded(_)) => 413,
            _ => 500,
        };
        Self::new(status, err.to_string())
    }
}

/// [`ApiKeyProvider`] reading model API credentials from OS Keychain via `aitools-native` (`SPEC-016-R6`, `INV-SEC-03`).
#[derive(Debug, Default, Clone, Copy)]
pub struct KeychainApiKeyProvider;

impl ApiKeyProvider for KeychainApiKeyProvider {
    fn get_api_key(&self, account: &str) -> aitools_ai::Result<Option<String>> {
        let store = KeyringSecretStore::default();
        if let Ok(Some(val)) = store.get_secret(account) {
            if !val.trim().is_empty() {
                return Ok(Some(val));
            }
        }
        if let Some(stripped) = account.strip_prefix("aitools.ai.") {
            if let Ok(Some(val)) = store.get_secret(&format!("ai:{stripped}")) {
                if !val.trim().is_empty() {
                    return Ok(Some(val));
                }
            }
        }
        for env_key in [
            "AITOOLS_AI_API_KEY",
            "OPENAI_API_KEY",
            "ANTHROPIC_API_KEY",
            "DEEPSEEK_API_KEY",
        ] {
            if let Ok(val) = std::env::var(env_key) {
                if !val.trim().is_empty() {
                    return Ok(Some(val));
                }
            }
        }
        Ok(None)
    }
}

/// Tagged launch result returned by `plugin:aitools|launch_item` (`SPEC-016-R2`, `#18`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
#[non_exhaustive]
pub enum LaunchResult {
    /// Sandbox WebView plugin window opened or focused.
    OpenedWindow {
        /// Plugin identifier.
        plugin_id: String,
        /// WebView window label (`plugin-<plugin_id>`).
        window_label: String,
        /// Whether the launcher main window should auto-hide.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        hide_main: Option<bool>,
    },
    /// Native desktop application launched via OS launcher.
    LaunchedApp {
        /// Display name of the launched application.
        app_name: String,
        /// Whether the launcher main window should auto-hide.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        hide_main: Option<bool>,
    },
    /// Headless ZTools list-mode plugin entered inside the main launcher window.
    ListMode {
        /// Active list session identifier.
        session_id: String,
        /// Owning plugin identifier.
        plugin_id: String,
        /// Human-readable plugin display name.
        plugin_name: String,
        /// Active feature code.
        feature_code: String,
        /// Optional placeholder text for the sub-input filter box.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        placeholder: Option<String>,
        /// Initial items pushed by `onPluginEnter` / `callbackSetList`.
        items: Vec<ListItem>,
        /// Optional resolved plugin icon URI for the in-place search box tag.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        plugin_icon: Option<String>,
        /// Whether `plugin_icon` is a pure-color monochrome icon (`Some(is_dark)`).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        plugin_icon_is_dark: Option<bool>,
    },
    /// Headless preload feature completed execution without opening a window.
    ExecutedHeadless {
        /// Owning plugin identifier.
        plugin_id: String,
        /// Executed feature code.
        feature_code: String,
        /// Optional human-readable summary message.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        message: Option<String>,
        /// Optional structured output payload.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        output: Option<Value>,
        /// Whether the launcher main window should auto-hide.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        hide_main: Option<bool>,
    },
    /// Zero-Webview Wasmtime plugin executed deterministically.
    WasmResult {
        /// Owning plugin identifier.
        plugin_id: String,
        /// Executed feature code or tool name.
        feature_code: String,
        /// Structured JSON execution output.
        output: Value,
    },
    /// Multi-step workflow macro started asynchronously.
    MacroStarted {
        /// Macro identifier.
        macro_id: String,
        /// Correlation trace identifier.
        trace_id: String,
    },
}

/// Response returned by `plugin:aitools|search_list_mode`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct ListSearchResponse {
    /// Active list session identifier.
    pub session_id: String,
    /// Filtered list items returned for the query.
    pub items: Vec<ListItem>,
}

/// Response returned by `plugin:aitools|select_list_item`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct SelectListResult {
    /// Whether selection handling succeeded.
    pub ok: bool,
    /// Whether the plugin requested exiting list/plugin mode.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub out_plugin: Option<bool>,
    /// Whether the main launcher window should hide after selection.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hide_main: Option<bool>,
    /// Optional status feedback message.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    /// Updated list items if the plugin navigated to a nested list.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub items: Option<Vec<ListItem>>,
}

/// Canonical `(plugin_id, feature_code)` identifier pair for launcher home sections and mutations (`SPEC-016-R2`).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct LauncherItemRef {
    /// Owning plugin or catalog identifier (for example, `"system-apps"` or `"clipboard-history"`).
    pub plugin_id: String,
    /// Feature code within the plugin, or `"app:<Name>"` for system applications.
    pub feature_code: String,
}

impl LauncherItemRef {
    /// Creates a new [`LauncherItemRef`].
    #[must_use]
    pub fn new(plugin_id: impl Into<String>, feature_code: impl Into<String>) -> Self {
        Self {
            plugin_id: plugin_id.into(),
            feature_code: feature_code.into(),
        }
    }
}

/// Zero-query launcher home sections returned by `plugin:aitools|launcher_home_sections` (`SPEC-016-R2`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct HomeSectionsResponse {
    /// Recently launched items (most recent first, capped at 36).
    pub recent: Vec<LauncherHit>,
    /// Pinned home items displayed in `已固定`.
    pub pinned: Vec<LauncherHit>,
    /// Curated home items matching `featured_home_items(limit)`.
    pub featured: Vec<LauncherHit>,
}

/// Host-only launcher state mutation dispatched via `plugin:aitools|launcher_mutate_state` (`SPEC-016-R2`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
#[non_exhaustive]
pub enum LauncherStateMutation {
    /// Pins `(plugin_id, feature_code)` to `已固定`.
    Pin {
        /// Owning plugin or catalog identifier.
        plugin_id: String,
        /// Target feature code.
        feature_code: String,
    },
    /// Unpins `(plugin_id, feature_code)` from `已固定`.
    Unpin {
        /// Owning plugin or catalog identifier.
        plugin_id: String,
        /// Target feature code.
        feature_code: String,
    },
    /// Replaces the persisted `已固定` order after drag-and-drop reordering.
    ReorderPinned {
        /// Ordered list of pinned item references.
        items: Vec<LauncherItemRef>,
    },
    /// Removes `(plugin_id, feature_code)` from `最近使用` and records exclusion until relaunched.
    RemoveRecent {
        /// Owning plugin or catalog identifier.
        plugin_id: String,
        /// Target feature code.
        feature_code: String,
    },
    /// Pins `(plugin_id, feature_code)` inside `匹配推荐` (`over`) without altering `已固定`.
    PinRecommendation {
        /// Owning plugin or catalog identifier.
        plugin_id: String,
        /// Target feature code.
        feature_code: String,
    },
    /// Unpins `(plugin_id, feature_code)` from `匹配推荐` (`over`).
    UnpinRecommendation {
        /// Owning plugin or catalog identifier.
        plugin_id: String,
        /// Target feature code.
        feature_code: String,
    },
    /// Moves an already-pinned recommendation to the front (`index = 0`) of `匹配推荐`.
    MoveRecommendationToFront {
        /// Owning plugin or catalog identifier.
        plugin_id: String,
        /// Target feature code.
        feature_code: String,
    },
}

#[derive(Debug, Default)]
pub(crate) struct IconAnalysisCache {
    pub(crate) entries: HashMap<String, Option<bool>>,
    pub(crate) order: VecDeque<String>,
}

impl IconAnalysisCache {
    pub(crate) fn insert_bounded(&mut self, key: String, val: Option<bool>, max_entries: usize) {
        if let std::collections::hash_map::Entry::Occupied(mut slot) =
            self.entries.entry(key.clone())
        {
            slot.insert(val);
            return;
        }
        while self.entries.len() >= max_entries {
            let Some(oldest) = self.order.pop_front() else {
                break;
            };
            self.entries.remove(&oldest);
        }
        self.order.push_back(key.clone());
        self.entries.insert(key, val);
    }
}

#[derive(Debug, Clone, Default)]
pub(crate) struct HostLauncherState {
    pub(crate) recent_history: Vec<LauncherItemRef>,
    pub(crate) pinned_items: Vec<LauncherItemRef>,
    pub(crate) pinned_initialized: bool,
    pub(crate) recommendation_pinned: Vec<LauncherItemRef>,
    pub(crate) usage_stats: HashMap<(String, String), u64>,
    pub(crate) removed_recent_keys: HashSet<(String, String)>,
}

/// Summary returned by `plugin:aitools|sync_ztools_dir` (`SPEC-016-R1`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncZtoolsResult {
    /// Directory path scanned for plugins.
    pub dir: String,
    /// Count of valid plugins indexed from `dir`.
    pub indexed_plugins: usize,
    /// Total features extracted across indexed plugins.
    pub indexed_features: usize,
    /// Non-fatal per-directory manifest load diagnostics.
    pub errors: Vec<String>,
}

/// Active preload runtime entry telemetry displayed in DSH (`SPEC-015-R2b`, `SPEC-016-R2`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreloadPluginStatus {
    /// Plugin identifier.
    pub plugin_id: String,
    /// Active execution tier (`"WebViewOnly"`, `"QuickJsNodeCompat"`, or `"SystemNodeFallback"`).
    pub active_tier: String,
    /// Whether this plugin declares a CommonJS preload entry.
    pub has_preload: bool,
    /// Timestamp (Unix ms) of the most recent preload invocation, if loaded.
    pub last_used_ms: Option<u64>,
}

/// Snapshot returned by `plugin:aitools|dsh_preload_status`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DshPreloadSummary {
    /// Configured execution mode (`"PureRustOnly"` or `"RustFirstWithFallback"`).
    pub execution_mode: String,
    /// Cumulative number of Tier-3 `SystemNodeFallback` compatibility gap triggers.
    pub node_compat_gap_count: u64,
    /// Per-plugin preload runtime tier breakdown.
    pub plugins: Vec<PreloadPluginStatus>,
}

/// Specification passed to [`HostWindowController::open_plugin_window`].
pub struct PluginWindowSpec<'a> {
    /// Plugin identifier used for `plugin-<id>` window labeling.
    pub plugin_id: &'a str,
    /// Relative asset path or external `http(s)://` entry URL.
    pub entry_path: &'a str,
    /// Window title shown in native chrome.
    pub title: &'a str,
    /// Initial logical window width.
    pub width: f64,
    /// Initial logical window height.
    pub height: f64,
    /// Preload `window.<prop>` exports injected as RPC stubs (`INV-SEC-02`).
    pub exported_props: &'a [ExportedWindowProp],
    /// Optional `pluginEnter` action payload delivered after window launch.
    pub init_action: Option<Value>,
}

/// Core shared engine handles passed into [`PluginSessionManager::try_new`].
pub struct SessionDependencies<'a> {
    /// Persistent per-plugin LMDB storage engine.
    pub storage: Arc<StorageEngine>,
    /// Optional structured telemetry subscriber handle.
    pub telemetry: Option<Arc<TelemetryHandle>>,
    /// Plugin mount directory registry.
    pub mounts: PluginMountRegistry,
    /// Hybrid feature search index.
    pub search_index: Arc<RwLock<FeatureSearchIndex>>,
    /// AI model & quota broker.
    pub model_broker: Arc<RwLock<ModelBroker>>,
    /// Runtime DSH fault injection switches.
    pub faults: Arc<Mutex<FaultInjectionConfig>>,
    /// Seed features retained across index rebuilds.
    pub initial_features: &'a [FeatureEntry],
}

/// Abstraction over desktop window, notification, dialog, and shell integrations for headless tests and Tauri live runs.
pub trait HostWindowController: Send + Sync {
    /// Opens or focuses a sandboxed plugin WebView window described by `spec`.
    ///
    /// # Errors
    ///
    /// Returns [`crate::PluginError`] if constructing or focusing the WebView fails.
    fn open_plugin_window(&self, spec: PluginWindowSpec<'_>) -> crate::Result<String>;

    /// Closes the sandboxed WebView window for `plugin_id` if open.
    ///
    /// # Errors
    ///
    /// Returns [`crate::PluginError`] if the window close operation fails.
    fn close_plugin_window(&self, plugin_id: &str) -> crate::Result<()>;

    /// Hides the main launcher window.
    ///
    /// # Errors
    ///
    /// Returns [`crate::PluginError`] if hiding fails.
    fn hide_main_window(&self) -> crate::Result<()>;

    /// Shows and focuses the main launcher window.
    ///
    /// # Errors
    ///
    /// Returns [`crate::PluginError`] if showing fails.
    fn show_main_window(&self) -> crate::Result<()>;

    /// Updates main launcher expand height.
    ///
    /// # Errors
    ///
    /// Returns [`crate::PluginError`] if resizing fails.
    fn set_expand_height(&self, height: f64) -> crate::Result<()>;

    /// Emits an event payload to the main/dsh shell windows.
    fn emit_event(&self, event: &str, payload: Value);

    /// Evaluates a ZTools lifecycle hook on an open `plugin-<plugin_id>` WebView.
    fn eval_plugin_lifecycle(&self, plugin_id: &str, event: &str, arg1: Value, arg2: Value);

    /// Whether a `plugin-<plugin_id>` WebView currently exists (`SPEC-015-R8a`).
    fn has_plugin_window(&self, _plugin_id: &str) -> bool {
        false
    }

    /// Opens the plugin page hidden and unfocused, without an entry action (`SPEC-015-R8a`).
    ///
    /// # Errors
    ///
    /// Returns [`crate::PluginError`] when the host cannot create plugin WebViews.
    fn open_hidden_plugin_window(&self, _spec: PluginWindowSpec<'_>) -> crate::Result<()> {
        Err(crate::PluginError::HostWindow(
            "hidden plugin pages are unavailable in this host".into(),
        ))
    }

    /// Evaluates a host-built script in an open `plugin-<plugin_id>` WebView; `true` once submitted.
    fn eval_plugin_script(&self, _plugin_id: &str, _script: &str) -> bool {
        false
    }

    /// Displays an OS notification.
    ///
    /// # Errors
    ///
    /// Returns [`crate::PluginError`] if the notification service rejects the request.
    fn show_notification(
        &self,
        title: &str,
        body: &str,
        click_feature_code: Option<&str>,
    ) -> crate::Result<()>;

    /// Opens an external HTTP(S)/URI link via the OS default handler.
    ///
    /// # Errors
    ///
    /// Returns [`crate::PluginError`] if opening fails.
    fn open_external(&self, url: &str) -> crate::Result<()>;

    /// Opens a filesystem path with the OS default application.
    ///
    /// # Errors
    ///
    /// Returns [`crate::PluginError`] if opening fails.
    fn open_path(&self, path: &str) -> crate::Result<()>;

    /// Highlights a file or folder in Finder / Explorer / file manager.
    ///
    /// # Errors
    ///
    /// Returns [`crate::PluginError`] if revealing fails.
    fn show_item_in_folder(&self, path: &str) -> crate::Result<()>;

    /// Plays the system alert beep.
    fn beep(&self);

    /// Shows a native open-file dialog if available.
    ///
    /// # Errors
    ///
    /// Returns [`crate::PluginError`] if the dialog backend fails.
    fn show_open_dialog(&self, options: &Value) -> crate::Result<Option<Vec<String>>>;

    /// Shows a native save-file dialog if available.
    ///
    /// # Errors
    ///
    /// Returns [`crate::PluginError`] if the dialog backend fails.
    fn show_save_dialog(&self, options: &Value) -> crate::Result<Option<String>>;
}

/// Headless fallback [`HostWindowController`] used in unit tests and CLI contexts.
#[derive(Debug, Default)]
pub struct NoopWindowController {
    /// Recorded notifications for deterministic verification.
    pub notifications: Mutex<Vec<(String, String)>>,
    /// Recorded opened plugin windows `(plugin_id, entry_path)`.
    pub opened_windows: Mutex<Vec<(String, String)>>,
    /// Recorded shell operations `(op, target)`.
    pub shell_actions: Mutex<Vec<(String, String)>>,
}

impl HostWindowController for NoopWindowController {
    fn open_plugin_window(&self, spec: PluginWindowSpec<'_>) -> crate::Result<String> {
        if let Ok(mut guard) = self.opened_windows.lock() {
            guard.push((spec.plugin_id.to_string(), spec.entry_path.to_string()));
        }
        Ok(format!("plugin-{}", spec.plugin_id))
    }

    fn close_plugin_window(&self, _plugin_id: &str) -> crate::Result<()> {
        Ok(())
    }

    fn hide_main_window(&self) -> crate::Result<()> {
        Ok(())
    }

    fn show_main_window(&self) -> crate::Result<()> {
        Ok(())
    }

    fn set_expand_height(&self, _height: f64) -> crate::Result<()> {
        Ok(())
    }

    fn emit_event(&self, _event: &str, _payload: Value) {}

    fn eval_plugin_lifecycle(&self, _plugin_id: &str, _event: &str, _arg1: Value, _arg2: Value) {}

    fn show_notification(
        &self,
        title: &str,
        body: &str,
        _click_feature_code: Option<&str>,
    ) -> crate::Result<()> {
        if let Ok(mut guard) = self.notifications.lock() {
            guard.push((title.to_string(), body.to_string()));
        }
        Ok(())
    }

    fn open_external(&self, url: &str) -> crate::Result<()> {
        if let Ok(mut guard) = self.shell_actions.lock() {
            guard.push(("openExternal".to_string(), url.to_string()));
        }
        Ok(())
    }

    fn open_path(&self, path: &str) -> crate::Result<()> {
        if let Ok(mut guard) = self.shell_actions.lock() {
            guard.push(("openPath".to_string(), path.to_string()));
        }
        Ok(())
    }

    fn show_item_in_folder(&self, path: &str) -> crate::Result<()> {
        if let Ok(mut guard) = self.shell_actions.lock() {
            guard.push(("showItemInFolder".to_string(), path.to_string()));
        }
        Ok(())
    }

    fn beep(&self) {
        if let Ok(mut guard) = self.shell_actions.lock() {
            guard.push(("beep".to_string(), String::new()));
        }
    }

    fn show_open_dialog(&self, _options: &Value) -> crate::Result<Option<Vec<String>>> {
        Ok(None)
    }

    fn show_save_dialog(&self, _options: &Value) -> crate::Result<Option<String>> {
        Ok(None)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ClipboardHistoryItem {
    pub(crate) id: String,
    #[serde(rename = "type")]
    pub(crate) kind: String,
    pub(crate) content: String,
    pub(crate) timestamp: u64,
}

pub(crate) struct ActivePreloadSession {
    pub(crate) runtime: Arc<PreloadRuntime>,
    pub(crate) load_info: PreloadLoadInfo,
    pub(crate) tier: PreloadTier,
    pub(crate) last_used: Mutex<(Instant, u64)>,
}

#[derive(Debug)]
struct SessionHostBridge {
    manager: Weak<PluginSessionManager>,
}

impl HostBridgeHandler for SessionHostBridge {
    fn callback_set_list_for(
        &self,
        plugin_id: &str,
        dispatch: Option<&str>,
        items: Vec<ListItem>,
    ) -> aitools_js_bridge::Result<()> {
        if let Some(mgr) = self.manager.upgrade() {
            mgr.handle_callback_set_list_for(plugin_id, dispatch, items);
        }
        Ok(())
    }

    fn db_op(&self, plugin_id: &str, op: &str, payload: Value) -> aitools_js_bridge::Result<Value> {
        let mgr = self
            .manager
            .upgrade()
            .ok_or_else(|| JsBridgeError::HostRpc("session manager dropped".into()))?;
        let full_op = if op.starts_with("db/") {
            op.to_string()
        } else {
            format!("db/{op}")
        };
        mgr.exec_sync_op(plugin_id, &full_op, payload, true)
            .map_err(|e| JsBridgeError::HostRpc(e.message))
    }

    fn clipboard_op(
        &self,
        plugin_id: &str,
        op: &str,
        payload: Value,
    ) -> aitools_js_bridge::Result<Value> {
        let mgr = self
            .manager
            .upgrade()
            .ok_or_else(|| JsBridgeError::HostRpc("session manager dropped".into()))?;
        let full_op = if op.starts_with("clipboard/") {
            op.to_string()
        } else {
            format!("clipboard/{op}")
        };
        mgr.exec_sync_op(plugin_id, &full_op, payload, true)
            .map_err(|e| JsBridgeError::HostRpc(e.message))
    }

    fn notification_op(
        &self,
        plugin_id: &str,
        op: &str,
        payload: Value,
    ) -> aitools_js_bridge::Result<Value> {
        let mgr = self
            .manager
            .upgrade()
            .ok_or_else(|| JsBridgeError::HostRpc("session manager dropped".into()))?;
        let full_op = if op.starts_with("notification/") {
            op.to_string()
        } else {
            format!("notification/{op}")
        };
        mgr.exec_sync_op(plugin_id, &full_op, payload, true)
            .map_err(|e| JsBridgeError::HostRpc(e.message))
    }

    fn window_op(
        &self,
        plugin_id: &str,
        op: &str,
        payload: Value,
    ) -> aitools_js_bridge::Result<Value> {
        let mgr = self
            .manager
            .upgrade()
            .ok_or_else(|| JsBridgeError::HostRpc("session manager dropped".into()))?;
        let full_op = if op.starts_with("window/") {
            op.to_string()
        } else {
            format!("window/{op}")
        };
        // A preload runs inside its plugin's own detached window, so the caller label is that window.
        let caller_label = format!("plugin-{plugin_id}");
        mgr.exec_sync_op_with_caller(plugin_id, &full_op, payload, true, Some(&caller_label))
            .map_err(|e| JsBridgeError::HostRpc(e.message))
    }

    fn shell_op(
        &self,
        plugin_id: &str,
        op: &str,
        payload: Value,
    ) -> aitools_js_bridge::Result<Value> {
        let mgr = self
            .manager
            .upgrade()
            .ok_or_else(|| JsBridgeError::HostRpc("session manager dropped".into()))?;
        let full_op = if op.starts_with("shell/") {
            op.to_string()
        } else {
            format!("shell/{op}")
        };
        mgr.exec_sync_op(plugin_id, &full_op, payload, true)
            .map_err(|e| JsBridgeError::HostRpc(e.message))
    }

    fn system_op(
        &self,
        plugin_id: &str,
        op: &str,
        payload: Value,
    ) -> aitools_js_bridge::Result<Value> {
        let mgr = self
            .manager
            .upgrade()
            .ok_or_else(|| JsBridgeError::HostRpc("session manager dropped".into()))?;
        let full_op = if op.starts_with("system/") || op.starts_with("display/") {
            op.to_string()
        } else {
            format!("system/{op}")
        };
        mgr.exec_sync_op(plugin_id, &full_op, payload, true)
            .map_err(|e| JsBridgeError::HostRpc(e.message))
    }

    fn features_op(
        &self,
        plugin_id: &str,
        op: &str,
        payload: Value,
    ) -> aitools_js_bridge::Result<Value> {
        let mgr = self
            .manager
            .upgrade()
            .ok_or_else(|| JsBridgeError::HostRpc("session manager dropped".into()))?;
        let full_op = if op.starts_with("features/") {
            op.to_string()
        } else {
            format!("features/{op}")
        };
        mgr.exec_sync_op(plugin_id, &full_op, payload, true)
            .map_err(|e| JsBridgeError::HostRpc(e.message))
    }

    fn dialog_op(
        &self,
        plugin_id: &str,
        op: &str,
        payload: Value,
    ) -> aitools_js_bridge::Result<Value> {
        let mgr = self
            .manager
            .upgrade()
            .ok_or_else(|| JsBridgeError::HostRpc("session manager dropped".into()))?;
        let full_op = if op.starts_with("dialog/") {
            op.to_string()
        } else {
            format!("dialog/{op}")
        };
        mgr.exec_sync_op(plugin_id, &full_op, payload, true)
            .map_err(|e| JsBridgeError::HostRpc(e.message))
    }

    fn ai_op(&self, plugin_id: &str, op: &str, payload: Value) -> aitools_js_bridge::Result<Value> {
        let mgr = self
            .manager
            .upgrade()
            .ok_or_else(|| JsBridgeError::HostRpc("session manager dropped".into()))?;
        let full_op = if op.starts_with("ai/") {
            op.to_string()
        } else {
            format!("ai/{op}")
        };
        mgr.exec_sync_op(plugin_id, &full_op, payload, true)
            .map_err(|e| JsBridgeError::HostRpc(e.message))
    }

    fn input_op(
        &self,
        plugin_id: &str,
        op: &str,
        payload: Value,
    ) -> aitools_js_bridge::Result<Value> {
        let mgr = self
            .manager
            .upgrade()
            .ok_or_else(|| JsBridgeError::HostRpc("session manager dropped".into()))?;
        let full_op = if op.starts_with("system/") || op.starts_with("input/") {
            op.to_string()
        } else {
            format!("system/{op}")
        };
        mgr.exec_sync_op(plugin_id, &full_op, payload, true)
            .map_err(|e| JsBridgeError::HostRpc(e.message))
    }

    fn http_op(
        &self,
        plugin_id: &str,
        op: &str,
        payload: Value,
    ) -> aitools_js_bridge::Result<Value> {
        let mgr = self
            .manager
            .upgrade()
            .ok_or_else(|| JsBridgeError::HostRpc("session manager dropped".into()))?;
        let caps = mgr.resolve_preload_capabilities(plugin_id);
        if !caps.allow_net {
            return Err(JsBridgeError::HostRpc(format!(
                "permission denied (403): plugin '{plugin_id}' lacks network permission for {op}"
            )));
        }
        mgr.execute_http_request(plugin_id, op, &payload)
            .map_err(|e| JsBridgeError::HostRpc(e.message))
    }
}

/// Coordinates loaded plugins, 3-tier `PreloadRuntime` sessions, `aitools-sync://` dispatch,
/// clipboard/OS/dialog/notification bridges, and launcher item execution (`SPEC-015` v2.0, `SPEC-016`).
pub struct PluginSessionManager {
    pub(crate) self_weak: Mutex<Weak<PluginSessionManager>>,
    pub(crate) storage: Arc<StorageEngine>,
    pub(crate) telemetry: Option<Arc<TelemetryHandle>>,
    pub(crate) mounts: PluginMountRegistry,
    pub(crate) search_index: Arc<RwLock<FeatureSearchIndex>>,
    pub(crate) wasm_host: LazyWasmHost,
    pub(crate) model_broker: Arc<RwLock<ModelBroker>>,
    pub(crate) faults: Arc<Mutex<FaultInjectionConfig>>,
    pub(crate) clipboard: RwLock<Arc<dyn ClipboardProvider>>,
    pub(crate) window_controller: RwLock<Arc<dyn HostWindowController>>,
    pub(crate) http_client: reqwest::Client,
    pub(crate) execution_mode: RwLock<PreloadExecutionMode>,
    pub(crate) app_version: RwLock<Option<String>>,
    /// Opt-in error spool (`SPEC-028`); `None` until the desktop runtime enables it.
    pub(crate) error_telemetry: RwLock<Option<Arc<aitools_telemetry::errors::ErrorTelemetry>>>,
    pub(crate) base_features: RwLock<Vec<FeatureEntry>>,
    pub(crate) loaded_plugins: RwLock<HashMap<String, LoadedPlugin>>,
    pub(crate) plugin_enablement: Arc<crate::plugin_enablement::PluginEnablement>,
    pub(crate) app_catalog: RwLock<HashMap<String, LauncherApp>>,
    pub(crate) preload_sessions: Mutex<HashMap<String, Arc<ActivePreloadSession>>>,
    pub(crate) list_sessions: Mutex<HashMap<String, crate::list_mode::ListModeSession>>,
    pub(crate) active_list_session_by_plugin: Mutex<HashMap<String, String>>,
    pub(crate) active_list_sinks: Mutex<HashMap<String, Arc<dyn ListPushSink>>>,
    pub(crate) dynamic_features: RwLock<HashMap<String, Vec<Feature>>>,
    pub(crate) sub_input_values: RwLock<HashMap<String, String>>,
    pub(crate) window_flag_hints: Mutex<HashMap<String, (bool, bool)>>,
    pub(crate) active_ai_aborts: Mutex<HashMap<String, Arc<AtomicBool>>>,
    pub(crate) clipboard_history: Mutex<Vec<ClipboardHistoryItem>>,
    pub(crate) launcher_state: Mutex<HostLauncherState>,
    pub(crate) icon_analysis_cache: Mutex<IconAnalysisCache>,
    pub(crate) node_compat_gap_count: AtomicU64,
    pub(crate) session_seq: AtomicU64,
    pub(crate) main_push_pages: crate::main_push_page::MainPushPages,
}

impl std::fmt::Debug for PluginSessionManager {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PluginSessionManager")
            .field("has_telemetry", &self.telemetry.is_some())
            .field(
                "node_compat_gap_count",
                &self.node_compat_gap_count.load(Ordering::Relaxed),
            )
            .finish_non_exhaustive()
    }
}

impl PluginSessionManager {
    /// Creates a new [`PluginSessionManager`] wired to shared core engines.
    ///
    /// # Errors
    ///
    /// Returns [`crate::PluginError::Http`] if building the shared HTTP client fails.
    pub fn try_new(deps: SessionDependencies<'_>) -> crate::Result<Arc<Self>> {
        let http_client = reqwest::Client::builder()
            .timeout(Duration::from_secs(DEFAULT_HTTP_TIMEOUT_SECS))
            .build()?;
        let execution_mode = resolve_env_execution_mode();
        let initial_launcher_state = crate::session_ops::load_host_launcher_state(&deps.storage);
        let plugin_enablement = crate::plugin_enablement::PluginEnablement::load(&deps.storage)?;
        let manager = Arc::new(Self {
            self_weak: Mutex::new(Weak::new()),
            storage: deps.storage,
            telemetry: deps.telemetry,
            mounts: deps.mounts,
            search_index: deps.search_index,
            wasm_host: LazyWasmHost::default(),
            model_broker: deps.model_broker,
            faults: deps.faults,
            clipboard: RwLock::new(Arc::new(SystemClipboard)),
            window_controller: RwLock::new(Arc::new(NoopWindowController::default())),
            http_client,
            execution_mode: RwLock::new(execution_mode),
            app_version: RwLock::new(None),
            error_telemetry: RwLock::new(None),
            base_features: RwLock::new(deps.initial_features.to_vec()),
            loaded_plugins: RwLock::new(HashMap::new()),
            plugin_enablement,
            app_catalog: RwLock::new(HashMap::new()),
            preload_sessions: Mutex::new(HashMap::new()),
            list_sessions: Mutex::new(HashMap::new()),
            active_list_session_by_plugin: Mutex::new(HashMap::new()),
            active_list_sinks: Mutex::new(HashMap::new()),
            dynamic_features: RwLock::new(HashMap::new()),
            sub_input_values: RwLock::new(HashMap::new()),
            window_flag_hints: Mutex::new(HashMap::new()),
            active_ai_aborts: Mutex::new(HashMap::new()),
            clipboard_history: Mutex::new(Vec::new()),
            launcher_state: Mutex::new(initial_launcher_state),
            icon_analysis_cache: Mutex::new(IconAnalysisCache::default()),
            node_compat_gap_count: AtomicU64::new(0),
            session_seq: AtomicU64::new(0),
            main_push_pages: crate::main_push_page::MainPushPages::default(),
        });
        if let Ok(mut guard) = manager.self_weak.lock() {
            *guard = Arc::downgrade(&manager);
        }
        Ok(manager)
    }

    /// Replaces the host window/dialog/notification controller (used on live Tauri setup).
    pub fn set_window_controller(&self, controller: Arc<dyn HostWindowController>) {
        if let Ok(mut guard) = self.window_controller.write() {
            *guard = controller;
        }
    }

    /// Replaces the clipboard provider (used in deterministic headless tests).
    pub fn set_clipboard_provider(&self, provider: Arc<dyn ClipboardProvider>) {
        if let Ok(mut guard) = self.clipboard.write() {
            *guard = provider;
        }
    }

    /// Overrides the preload execution mode (`PureRustOnly` vs `RustFirstWithFallback`).
    pub fn set_execution_mode(&self, mode: PreloadExecutionMode) {
        if let Ok(mut guard) = self.execution_mode.write() {
            *guard = mode;
        }
    }

    /// Returns the active [`PreloadExecutionMode`].
    #[must_use]
    pub fn execution_mode(&self) -> PreloadExecutionMode {
        self.execution_mode
            .read()
            .map_or(PreloadExecutionMode::RustFirstWithFallback, |g| *g)
    }

    pub(crate) fn window_controller(&self) -> Arc<dyn HostWindowController> {
        self.window_controller.read().map_or_else(
            |_| Arc::new(NoopWindowController::default()) as Arc<dyn HostWindowController>,
            |g| Arc::clone(&*g),
        )
    }

    pub(crate) fn clipboard(&self) -> Arc<dyn ClipboardProvider> {
        self.clipboard.read().map_or_else(
            |_| Arc::new(SystemClipboard) as Arc<dyn ClipboardProvider>,
            |g| Arc::clone(&*g),
        )
    }

    /// Registers a single pre-loaded [`LoadedPlugin`] and rebuilds the search index.
    ///
    /// # Errors
    ///
    /// Returns [`crate::PluginError`] if mounting the plugin root or rebuilding the search index fails.
    pub fn register_loaded_plugin(&self, plugin: LoadedPlugin) -> crate::Result<()> {
        let mut control = self.plugin_enablement.lock()?;
        let stamp = crate::plugin_source::SourceStamp::from_scan(&plugin).ok_or_else(|| {
            crate::PluginError::InvalidInput("plugin source changed during registration".into())
        })?;
        if plugin.id == "system-apps" {
            return Err(crate::PluginError::InvalidInput(
                "reserved plugin ID: system-apps".into(),
            ));
        }
        let mut plugins = self
            .loaded_plugins
            .write()
            .map_err(|_| crate::PluginError::LockPoisoned("loaded_plugins"))?;
        if plugins
            .get(&plugin.id)
            .is_some_and(|existing| existing.root_dir != plugin.root_dir)
        {
            return Err(crate::PluginError::InvalidInput(format!(
                "{}: plugin ID conflicts with another root",
                plugin.id
            )));
        }
        self.mounts.register_root(&plugin.id, &plugin.root_dir)?;
        control.sources.insert(plugin.id.clone(), stamp);
        plugins.insert(plugin.id.clone(), plugin);
        drop(plugins);
        drop(control);
        self.rebuild_search_index()
    }

    /// Registers desktop applications discovered by `AppCatalog` and rebuilds the search index.
    ///
    /// # Errors
    ///
    /// Returns [`crate::PluginError`] if rebuilding the search index fails.
    pub fn register_apps(&self, apps: Vec<LauncherApp>) -> crate::Result<()> {
        if let Ok(mut guard) = self.app_catalog.write() {
            for app in apps {
                let code = format!("app:{}", app.name);
                guard.insert(code, app);
            }
        }
        self.rebuild_search_index()
    }

    /// Rebuilds the shared [`FeatureSearchIndex`] from base features, registered apps, loaded plugins, and dynamic features.
    ///
    /// # Errors
    ///
    /// Returns [`crate::PluginError`] if compiling any feature command regex fails or locks are poisoned.
    pub fn rebuild_search_index(&self) -> crate::Result<()> {
        let state = self.plugin_enablement.lock()?;
        let next_index =
            self.build_search_index(&state.disabled, &state.builtin, &state.sources)?;
        let mut idx_guard = self
            .search_index
            .write()
            .map_err(|_| crate::PluginError::LockPoisoned("search_index"))?;
        *idx_guard = next_index;
        Ok(())
    }

    pub(crate) fn build_search_index(
        &self,
        disabled: &HashSet<String>,
        builtin: &HashSet<String>,
        sources: &HashMap<String, crate::plugin_source::SourceStamp>,
    ) -> crate::Result<FeatureSearchIndex> {
        let mut all_features: Vec<FeatureEntry> = self
            .base_features
            .read()
            .map_err(|_| crate::PluginError::LockPoisoned("base_features"))?
            .clone();
        let loaded_ids: HashSet<String> = self
            .loaded_plugins
            .read()
            .map_err(|_| crate::PluginError::LockPoisoned("loaded_plugins"))?
            .keys()
            .cloned()
            .collect();
        all_features.retain(|feature| {
            (!disabled.contains(&feature.plugin_id) || builtin.contains(&feature.plugin_id))
                && (!loaded_ids.contains(&feature.plugin_id)
                    || sources
                        .get(&feature.plugin_id)
                        .is_some_and(|stamp| stamp.metadata_matches()))
        });

        if let Ok(apps) = self.app_catalog.read() {
            let mut app_list: Vec<(&String, &LauncherApp)> = apps.iter().collect();
            app_list.sort_by(|a, b| a.0.cmp(b.0));
            for (code, app) in app_list {
                let mut cmds = vec![Cmd::Text(app.name.clone())];
                for alias in &app.aliases {
                    if !alias.eq_ignore_ascii_case(&app.name) {
                        cmds.push(Cmd::Text(alias.clone()));
                    }
                }
                let explain = app
                    .bundle_id
                    .as_deref()
                    .filter(|s| !s.is_empty())
                    .map_or_else(|| app.path.clone(), ToString::to_string);
                let icon = app
                    .icon_path
                    .as_deref()
                    .and_then(|p| self.mounts.register_icon(p));
                all_features.push(FeatureEntry {
                    code: code.clone(),
                    plugin_id: "system-apps".to_string(),
                    plugin_name: "Application".to_string(),
                    label: app.name.clone(),
                    icon,
                    explain,
                    cmds,
                    main_push: false,
                    priority: 75,
                });
            }
        }

        let platform = current_ztools_platform();
        let dyn_map = self
            .dynamic_features
            .read()
            .map_err(|_| crate::PluginError::LockPoisoned("dynamic_features"))?;
        if let Ok(plugins) = self.loaded_plugins.read() {
            let mut sorted_ids: Vec<&String> = plugins.keys().collect();
            sorted_ids.sort();
            for id in sorted_ids {
                if disabled.contains(id) && !builtin.contains(id) {
                    continue;
                }
                if let Some(plugin) = plugins.get(id) {
                    if sources
                        .get(id)
                        .is_none_or(|stamp| !stamp.metadata_matches())
                    {
                        continue;
                    }
                    let mut map_local_icon = |local_path: &Path| -> Option<String> {
                        if local_path
                            .extension()
                            .and_then(|e| e.to_str())
                            .is_some_and(|ext| ext.eq_ignore_ascii_case("svg"))
                        {
                            None
                        } else {
                            self.mounts.register_icon(local_path)
                        }
                    };
                    all_features.extend(
                        plugin.to_feature_entries_with_icon_mapper(
                            Some(platform),
                            &mut map_local_icon,
                        ),
                    );
                    if let Some(extra) = dyn_map.get(id) {
                        let plugin_icon = plugin
                            .resolve_icon_with_mapper(
                                plugin.declared_icon_raw(),
                                &mut map_local_icon,
                            )
                            .or_else(|| plugin.icon.clone());
                        for feat in extra {
                            let icon = plugin
                                .resolve_icon_with_mapper(feat.icon.as_deref(), &mut map_local_icon)
                                .or_else(|| plugin_icon.clone());
                            all_features.push(FeatureEntry {
                                code: feat.code.clone(),
                                plugin_id: plugin.id.clone(),
                                plugin_name: plugin.name.clone(),
                                label: feat.label.clone().unwrap_or_else(|| plugin.name.clone()),
                                icon,
                                explain: feat.explain.clone(),
                                cmds: feat.cmds.clone(),
                                main_push: feat.main_push,
                                priority: 95,
                            });
                        }
                    }
                }
            }
        }

        Ok(FeatureSearchIndex::try_build(&all_features)?)
    }

    /// Resolves accurate `LauncherHit.kind` hints from loaded plugin manifests (`"app"`, `"wasm"`, `"list"`, `"plugin"`).
    #[must_use]
    pub fn classify_hit_kind(&self, plugin_id: &str, feature_code: &str) -> Option<String> {
        if plugin_id == "system-apps" || feature_code.starts_with("app:") {
            return Some("app".to_string());
        }
        if feature_code.starts_with("macro:") {
            return Some("macro".to_string());
        }
        if let Ok(plugins) = self.loaded_plugins.read() {
            if let Some(plugin) = plugins.get(plugin_id) {
                return Some(classify_plugin_kind(plugin).to_string());
            }
        }
        None
    }

    /// Returns curated home-grid items combining built-in plugins, installed ZTools plugins,
    /// and popular macOS/desktop apps (`SPEC-016-R1`, `SPEC-017-R3`).
    #[must_use]
    pub fn featured_home_items(&self, limit: usize) -> Vec<LauncherHit> {
        let _ = self.ensure_pinned_seeded();
        let mut out = self.featured_home_items_raw(limit);
        self.enrich_hits(&mut out);
        out
    }

    /// Collects ordered built-in plugin, third-party ZTools plugin, and popular desktop app hits.
    /// When `register_icons` is `false` (for initial pin seeding), icon presence is still inspected
    /// without mutating `self.mounts`.
    fn collect_curated_buckets(
        &self,
        register_icons: bool,
    ) -> (Vec<LauncherHit>, Vec<LauncherHit>, Vec<LauncherHit>) {
        let platform = current_ztools_platform();
        let mut map_local_icon = |local_path: &Path| -> Option<String> {
            if local_path
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|ext| ext.eq_ignore_ascii_case("svg"))
            {
                None
            } else if register_icons {
                self.mounts.register_icon(local_path)
            } else {
                local_path
                    .is_file()
                    .then(|| local_path.to_string_lossy().into_owned())
            }
        };

        let available = self.plugin_enablement.lock().ok().map(|state| {
            (
                state
                    .disabled
                    .difference(&state.builtin)
                    .cloned()
                    .collect::<HashSet<_>>(),
                state.sources.clone(),
            )
        });
        let mut builtin_hits: Vec<LauncherHit> = Vec::new();
        let mut ztools_hits: Vec<LauncherHit> = Vec::new();
        if let Ok(plugins) = self.loaded_plugins.read() {
            let mut by_builtin: HashMap<&str, &LoadedPlugin> = HashMap::new();
            let mut others: Vec<&LoadedPlugin> = Vec::new();
            for plugin in plugins.values() {
                if available.as_ref().is_none_or(|(disabled, sources)| {
                    disabled.contains(&plugin.id)
                        || sources
                            .get(&plugin.id)
                            .is_none_or(|stamp| !stamp.metadata_matches())
                }) {
                    continue;
                }
                if let Some(pos) = CURATED_BUILTIN_ORDER.iter().position(|id| *id == plugin.id) {
                    by_builtin.insert(CURATED_BUILTIN_ORDER[pos], plugin);
                } else {
                    others.push(plugin);
                }
            }
            for builtin_id in CURATED_BUILTIN_ORDER {
                if let Some(plugin) = by_builtin.get(builtin_id) {
                    if let Some(hit) = plugin_primary_hit(plugin, platform, &mut map_local_icon) {
                        builtin_hits.push(hit);
                    }
                }
            }
            let mut ztools_candidates: Vec<(bool, String, LauncherHit)> = Vec::new();
            for plugin in others {
                if let Some(hit) = plugin_primary_hit(plugin, platform, &mut map_local_icon) {
                    let has_icon = hit.icon.is_some();
                    let sort_name = hit.label.to_ascii_lowercase();
                    ztools_candidates.push((!has_icon, sort_name, hit));
                }
            }
            ztools_candidates.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
            ztools_hits.extend(ztools_candidates.into_iter().map(|(_, _, hit)| hit));
        }

        let mut app_hits: Vec<LauncherHit> = Vec::new();
        if let Ok(apps) = self.app_catalog.read() {
            let mut ranked_apps: Vec<(usize, bool, String, &LauncherApp)> = Vec::new();
            for app in apps.values() {
                let rank = popular_app_rank(app);
                let has_icon = app.icon_path.is_some();
                ranked_apps.push((rank, !has_icon, app.name.to_ascii_lowercase(), app));
            }
            ranked_apps.sort_by(|a, b| {
                a.0.cmp(&b.0)
                    .then_with(|| a.1.cmp(&b.1))
                    .then_with(|| a.2.cmp(&b.2))
            });
            for (_, _, _, app) in ranked_apps {
                let explain = app
                    .bundle_id
                    .as_deref()
                    .filter(|s| !s.is_empty())
                    .map_or_else(|| app.path.clone(), ToString::to_string);
                let icon = if register_icons {
                    app.icon_path
                        .as_deref()
                        .and_then(|p| self.mounts.register_icon(p))
                } else {
                    None
                };
                app_hits.push(
                    LauncherHit::new(
                        format!("app:{}", app.name),
                        "system-apps",
                        &app.name,
                        0,
                        "featured",
                    )
                    .with_plugin_name("Application")
                    .with_description(&explain)
                    .with_icon(icon)
                    .with_kind(Some("app".to_string()))
                    .with_confidence(1.0)
                    .with_explain(explain)
                    .with_target_path(Some(app.path.clone())),
                );
            }
        }

        (builtin_hits, ztools_hits, app_hits)
    }

    pub(crate) fn featured_home_items_raw(&self, limit: usize) -> Vec<LauncherHit> {
        let cap = limit.clamp(1, 54);
        let (builtin_hits, ztools_hits, app_hits) = self.collect_curated_buckets(true);

        // Balance the initial 2-row (18-slot) viewport across built-ins, ZTools plugins, and
        // macOS apps, then fill remaining slots up to `cap`.
        let mut out: Vec<LauncherHit> = Vec::with_capacity(cap);
        let mut seen: HashSet<(String, String)> = HashSet::with_capacity(cap);
        let mut push_unique = |hit: LauncherHit, out: &mut Vec<LauncherHit>| {
            if out.len() >= cap {
                return;
            }
            if seen.insert((hit.plugin_id.clone(), hit.feature_code.clone())) {
                out.push(hit);
            }
        };

        let mut builtin_iter = builtin_hits.into_iter();
        let mut ztools_iter = ztools_hits.into_iter();
        let mut app_iter = app_hits.into_iter();

        for hit in builtin_iter.by_ref().take(6) {
            push_unique(hit, &mut out);
        }
        for hit in ztools_iter.by_ref().take(6) {
            push_unique(hit, &mut out);
        }
        for hit in app_iter.by_ref().take(6) {
            push_unique(hit, &mut out);
        }
        for hit in builtin_iter.chain(ztools_iter).chain(app_iter) {
            push_unique(hit, &mut out);
        }

        for (idx, hit) in out.iter_mut().enumerate() {
            hit.score = i32::try_from(100usize.saturating_sub(idx))
                .unwrap_or(1)
                .max(1);
        }
        out
    }

    /// Computes ~9 balanced curated item references for initial one-time `已固定` seeding.
    pub(crate) fn curated_pinned_seed_candidates(&self) -> Vec<LauncherItemRef> {
        let (builtin_hits, ztools_hits, app_hits) = self.collect_curated_buckets(false);
        let mut candidates = Vec::with_capacity(9);
        let mut seen: HashSet<(String, String)> = HashSet::with_capacity(9);

        let mut push_ref =
            |plugin_id: String, feature_code: String, out: &mut Vec<LauncherItemRef>| {
                if out.len() >= 9 {
                    return;
                }
                if seen.insert((plugin_id.clone(), feature_code.clone())) {
                    out.push(LauncherItemRef {
                        plugin_id,
                        feature_code,
                    });
                }
            };

        let mut b_iter = builtin_hits.into_iter();
        let mut z_iter = ztools_hits.into_iter();
        let mut a_iter = app_hits.into_iter();

        for h in b_iter.by_ref().take(3) {
            push_ref(h.plugin_id, h.feature_code, &mut candidates);
        }
        for h in z_iter.by_ref().take(3) {
            push_ref(h.plugin_id, h.feature_code, &mut candidates);
        }
        for h in a_iter.by_ref().take(3) {
            push_ref(h.plugin_id, h.feature_code, &mut candidates);
        }
        for h in b_iter.chain(z_iter).chain(a_iter) {
            push_ref(h.plugin_id, h.feature_code, &mut candidates);
        }
        if candidates.len() < 9 {
            if let Ok(base) = self.base_features.read() {
                for feat in base.iter() {
                    push_ref(feat.plugin_id.clone(), feat.code.clone(), &mut candidates);
                }
            }
        }
        candidates
    }

    /// Returns a loaded plugin descriptor by ID, if registered.
    #[must_use]
    pub fn loaded_plugin(&self, plugin_id: &str) -> Option<LoadedPlugin> {
        self.loaded_plugins
            .read()
            .ok()
            .and_then(|g| g.get(plugin_id).cloned())
    }

    /// Derives [`PreloadCapabilities`] from `plugin_id`'s manifest trust tier (`SPEC-015-R2`, `SPEC-016-R2`).
    #[must_use]
    pub fn resolve_preload_capabilities(&self, plugin_id: &str) -> PreloadCapabilities {
        let Ok(plugins) = self.loaded_plugins.read() else {
            return PreloadCapabilities::all();
        };
        let Some(plugin) = plugins.get(plugin_id) else {
            return PreloadCapabilities::all();
        };
        if plugin.v2.is_some() {
            return PreloadCapabilities {
                allow_fs: has_any_perm(&plugin.permissions, &["fs", "fs.*", "fs.read", "fs.write"]),
                allow_net: has_any_perm(&plugin.permissions, &["network", "net", "net.*", "http"]),
                allow_child_process: has_any_perm(
                    &plugin.permissions,
                    &["shell.exec", "child_process", "process.exec"],
                ),
            };
        }
        PreloadCapabilities::all()
    }

    /// Attaches the opt-in error spool (`SPEC-028-R8`). Without it every record call is a no-op.
    pub fn set_error_telemetry(&self, telemetry: Arc<aitools_telemetry::errors::ErrorTelemetry>) {
        if let Ok(mut guard) = self.error_telemetry.write() {
            *guard = Some(telemetry);
        }
    }

    /// Records the packaged application version once the live app handle is attached (`SPEC-015-R6i`).
    pub fn set_app_version(&self, version: impl Into<String>) {
        if let Ok(mut guard) = self.app_version.write() {
            *guard = Some(version.into());
        }
    }

    /// Returns the packaged application version, or this crate's version in headless runs.
    #[must_use]
    pub fn host_app_version(&self) -> String {
        self.app_version
            .read()
            .ok()
            .and_then(|guard| guard.clone())
            .unwrap_or_else(|| env!("CARGO_PKG_VERSION").to_string())
    }

    /// Returns the preload `HostBridgeHandler` for permission-gate regressions (`SPEC-016-R4a`).
    #[cfg(test)]
    pub(crate) fn host_bridge_handler_for_test(&self) -> Arc<dyn HostBridgeHandler> {
        self.build_bridge_handler()
    }

    /// Checks manifest permission declarations for v2 `aitools.manifest.json` plugins (`SPEC-016-R4`).
    ///
    /// Legacy v1 ZTools `plugin.json` manifests (which do not carry an `aitools.manifest.json` `permissions`
    /// array) retain compatibility across the **known** host op surface only: an op that is not part of
    /// the known host op table (`required_permissions_for_op`) is denied for v1 and v2 alike instead of
    /// falling through to a "no permission required" default. An unknown `plugin_id` — one that is not
    /// loaded — is denied for every op, so neither the v1 compatibility path nor the permission-free table
    /// can be reached without a loaded plugin behind the call (`SPEC-016-R4a`).
    ///
    /// # Errors
    ///
    /// Returns [`SyncOpError`] with status `403` when `plugin_id` is not loaded, when `op` is outside the
    /// known host surface, or when a v2 manifest lacks the permission required by `op`; status `500` when
    /// the loaded-plugin table cannot be read.
    pub fn check_sync_permission(
        &self,
        plugin_id: &str,
        op: &str,
    ) -> std::result::Result<(), SyncOpError> {
        let Some(required) = required_permissions_for_op(op) else {
            return Err(SyncOpError::permission_denied(
                "unknown_op",
                format!("op '{op}' is not part of the host sync surface for plugin '{plugin_id}'"),
            ));
        };
        let plugins = self
            .loaded_plugins
            .read()
            .map_err(|_| SyncOpError::new(500, "loaded plugin table lock poisoned"))?;
        let Some(plugin) = plugins.get(plugin_id) else {
            return Err(SyncOpError::permission_denied(
                "unknown_plugin",
                format!("plugin '{plugin_id}' is not loaded"),
            ));
        };
        if plugin.v2.is_none() {
            return Ok(());
        }
        let perms = &plugin.permissions;
        if required.is_empty() || has_any_perm(perms, required) {
            return Ok(());
        }
        Err(SyncOpError::permission_denied(
            "permission_not_declared",
            format!(
                "plugin '{plugin_id}' manifest does not declare any of {:?}",
                required
            ),
        ))
    }

    fn build_bridge_handler(&self) -> Arc<dyn HostBridgeHandler> {
        let weak = self
            .self_weak
            .lock()
            .map_or_else(|_| Weak::new(), |g| g.clone());
        Arc::new(SessionHostBridge { manager: weak })
    }

    /// Loads (or returns cached) 3-tier [`PreloadRuntime`] session for `plugin_id` (`SPEC-015-R2`).
    ///
    /// # Errors
    ///
    /// Returns [`SyncOpError`] if the plugin has no preload, cannot be loaded under active mode, or locks fail.
    pub fn get_or_load_preload_session(
        &self,
        plugin_id: &str,
    ) -> std::result::Result<(Arc<PreloadRuntime>, PreloadLoadInfo), SyncOpError> {
        let _permit = self
            .plugin_enablement
            .enter(plugin_id)
            .map_err(|err| SyncOpError::forbidden(err.to_string()))?;
        if !self.source_current(plugin_id) {
            return Err(SyncOpError::not_found("plugin source is unavailable"));
        }
        let existing = {
            let guard = self
                .preload_sessions
                .lock()
                .map_err(|_| SyncOpError::new(500, "preload session map lock poisoned"))?;
            guard.get(plugin_id).cloned()
        };
        if let Some(entry) = existing {
            if entry.runtime.is_alive() {
                if let Ok(mut ts) = entry.last_used.lock() {
                    *ts = (Instant::now(), now_unix_ms());
                }
                return Ok((Arc::clone(&entry.runtime), entry.load_info.clone()));
            }
        }
        self.load_fresh_preload_session(plugin_id)
    }

    fn load_fresh_preload_session(
        &self,
        plugin_id: &str,
    ) -> std::result::Result<(Arc<PreloadRuntime>, PreloadLoadInfo), SyncOpError> {
        let plugin = self
            .loaded_plugin(plugin_id)
            .ok_or_else(|| SyncOpError::not_found(format!("plugin '{plugin_id}' is not loaded")))?;
        let preload_rel = plugin.preload.as_deref().ok_or_else(|| {
            SyncOpError::not_found(format!("plugin '{plugin_id}' declares no preload script"))
        })?;
        let preload_path = plugin.root_dir.join(preload_rel);
        if !preload_path.is_file() {
            return Err(SyncOpError::not_found(format!(
                "preload file missing: {}",
                preload_path.display()
            )));
        }

        let mode = self.execution_mode();
        let caps = self.resolve_preload_capabilities(plugin_id);
        let runtime = Arc::new(PreloadRuntime::new(mode, caps, self.build_bridge_handler()));
        let load_info = match runtime.load(&preload_path, plugin_id, &plugin.root_dir) {
            Ok(info) => info,
            Err(JsBridgeError::NodeCompatGap { capability, .. }) => {
                self.node_compat_gap_count.fetch_add(1, Ordering::Relaxed);
                warn!(
                    target: "aitools::node_compat_gap",
                    plugin_id = %plugin_id,
                    capability = %capability,
                    mode = ?mode,
                    "QuickJS node compatibility gap blocked or deferred preload"
                );
                return Err(SyncOpError::new(
                    500,
                    format!("preload node compat gap ({capability}) for plugin '{plugin_id}'"),
                ));
            }
            Err(err) => {
                return Err(SyncOpError::new(
                    500,
                    format!("failed to load preload for '{plugin_id}': {err}"),
                ));
            }
        };

        let tier = runtime.active_tier();
        if tier == PreloadTier::SystemNodeFallback {
            self.node_compat_gap_count.fetch_add(1, Ordering::Relaxed);
            warn!(
                target: "aitools::node_compat_gap",
                plugin_id = %plugin_id,
                "plugin fell back to Tier 3 SystemNodeFallback"
            );
        }

        let entry = Arc::new(ActivePreloadSession {
            runtime: Arc::clone(&runtime),
            load_info: load_info.clone(),
            tier,
            last_used: Mutex::new((Instant::now(), now_unix_ms())),
        });
        if let Ok(mut guard) = self.preload_sessions.lock() {
            guard.insert(plugin_id.to_string(), entry);
        }
        Ok((runtime, load_info))
    }

    /// Shuts down preload sessions that have been idle longer than `idle_ttl`.
    pub fn evict_idle_sessions(&self, idle_ttl: Duration) -> usize {
        let now = Instant::now();
        let expired: Vec<Arc<PreloadRuntime>> = match self.preload_sessions.lock() {
            Ok(mut guard) => {
                let mut to_remove = Vec::new();
                for (id, entry) in guard.iter() {
                    if let Ok(ts) = entry.last_used.lock() {
                        if now.duration_since(ts.0) >= idle_ttl {
                            to_remove.push(id.clone());
                        }
                    }
                }
                to_remove
                    .into_iter()
                    .filter_map(|id| guard.remove(&id).map(|e| Arc::clone(&e.runtime)))
                    .collect()
            }
            Err(_) => return 0,
        };
        let count = expired.len();
        for rt in expired {
            let _ = rt.plugin_out(true);
            let _ = rt.shutdown();
        }
        count
    }

    /// Shuts down all active preload sidecars cleanly (called on desktop exit).
    pub fn shutdown_all(&self) {
        let entries: Vec<Arc<PreloadRuntime>> = match self.preload_sessions.lock() {
            Ok(mut guard) => guard.drain().map(|(_, e)| Arc::clone(&e.runtime)).collect(),
            Err(_) => Vec::new(),
        };
        for rt in entries {
            let _ = rt.plugin_out(true);
            let _ = rt.shutdown();
        }
    }

    /// Returns a live snapshot of execution mode, Tier-3 gap counts, and active preload tiers for DSH.
    #[must_use]
    pub fn preload_status_summary(&self) -> DshPreloadSummary {
        let mode = match self.execution_mode() {
            PreloadExecutionMode::PureRustOnly => "PureRustOnly",
            PreloadExecutionMode::RustFirstWithFallback => "RustFirstWithFallback",
        };
        let mut plugins_out = Vec::new();
        let active_map: HashMap<String, (PreloadTier, u64)> = self
            .preload_sessions
            .lock()
            .map(|guard| {
                guard
                    .iter()
                    .map(|(k, v)| {
                        let ts = v.last_used.lock().map_or(0, |t| t.1);
                        (k.clone(), (v.tier, ts))
                    })
                    .collect()
            })
            .unwrap_or_default();

        if let Ok(plugins) = self.loaded_plugins.read() {
            let mut ids: Vec<&String> = plugins.keys().collect();
            ids.sort();
            for id in ids {
                if let Some(p) = plugins.get(id) {
                    let (tier, last_used_ms) = if let Some((t, ts)) = active_map.get(id) {
                        (format_tier(*t), Some(*ts))
                    } else if p.preload.is_some() {
                        ("QuickJsNodeCompat (ready)".to_string(), None)
                    } else {
                        ("WebViewOnly".to_string(), None)
                    };
                    plugins_out.push(PreloadPluginStatus {
                        plugin_id: id.clone(),
                        active_tier: tier,
                        has_preload: p.preload.is_some(),
                        last_used_ms,
                    });
                }
            }
        }

        DshPreloadSummary {
            execution_mode: mode.to_string(),
            node_compat_gap_count: self.node_compat_gap_count.load(Ordering::Relaxed),
            plugins: plugins_out,
        }
    }
}

pub(crate) fn resolve_env_execution_mode() -> PreloadExecutionMode {
    match std::env::var("AITOOLS_PURE_RUST_PRELOAD") {
        Ok(val)
            if matches!(
                val.trim().to_ascii_lowercase().as_str(),
                "1" | "true" | "yes"
            ) =>
        {
            PreloadExecutionMode::PureRustOnly
        }
        _ => PreloadExecutionMode::RustFirstWithFallback,
    }
}

fn format_tier(tier: PreloadTier) -> String {
    match tier {
        PreloadTier::WebViewOnly => "WebViewOnly".to_string(),
        PreloadTier::QuickJsNodeCompat => "QuickJsNodeCompat".to_string(),
        PreloadTier::SystemNodeFallback => "SystemNodeFallback".to_string(),
    }
}

fn has_any_perm(perms: &[String], accepted: &[&str]) -> bool {
    perms.iter().any(|p| {
        accepted
            .iter()
            .any(|candidate| p.eq_ignore_ascii_case(candidate))
    })
}

/// Permission families required by each op on the host's known `aitools-sync://` surface (`SPEC-016-R4`).
///
/// `None` means the op is **not** part of that surface and must be denied; `Some(&[])` means the op is
/// known and deliberately requires no manifest permission. The table is exhaustive on purpose: an
/// unlisted op used to fall into a no-permission default branch, which silently granted every future op.
pub(crate) fn required_permissions_for_op(op: &str) -> Option<&'static [&'static str]> {
    const NONE: &[&str] = &[];
    const DB_READ: &[&str] = &["db.read", "db.*", "db"];
    const DB_WRITE: &[&str] = &["db.write", "db.*", "db"];
    const CLIPBOARD_READ: &[&str] = &["clipboard.read", "clipboard.*", "clipboard"];
    const CLIPBOARD_WRITE: &[&str] = &["clipboard.write", "clipboard.*", "clipboard"];
    const NOTIFICATION: &[&str] = &["notification", "notifications"];
    const SHELL_OPEN: &[&str] = &["shell.open", "shell.exec", "shell.*", "opener"];
    const AI: &[&str] = &["ai.fast", "ai.balanced", "ai.deep", "ai.*"];
    const NETWORK: &[&str] = &["network", "net", "net.*", "http"];

    Some(match op {
        "db/get" | "db/allDocs" | "db/getAttachment" | "db/getAttachmentType" => DB_READ,
        "db/put" | "db/remove" | "db/bulkDocs" | "db/putAttachment" | "db/removeAttachment" => {
            DB_WRITE
        }
        "clipboard/readText"
        | "clipboard/readImage"
        | "clipboard/getCopyedFiles"
        | "clipboard/getHistory"
        | "clipboard/search" => CLIPBOARD_READ,
        "clipboard/copyText"
        | "clipboard/copyImage"
        | "clipboard/copyFile"
        | "clipboard/paste"
        | "clipboard/deleteItem"
        | "clipboard/clearHistory" => CLIPBOARD_WRITE,
        "notification/show" => NOTIFICATION,
        "shell/openExternal" | "shell/openPath" | "shell/showItemInFolder" => SHELL_OPEN,
        "ai/chat" | "ai/allModels" | "ai/abort" => AI,
        // Known and deliberately permission-free: window/lifecycle, environment reads, display metrics,
        // dynamic features, native dialogs, and the plugin's own preload bridge. They were permission-free
        // before this table existed; changing that is a separate compatibility decision.
        "shell/beep"
        | "window/setSubInput"
        | "window/setSubInputValue"
        | "window/removeSubInput"
        | "window/subInputFocus"
        | "window/subInputBlur"
        | "window/subInputSelect"
        | "window/redirect"
        | "window/outPlugin"
        | "window/hideMainWindow"
        | "window/hideMainWindowTypeString"
        | "window/showMainWindow"
        | "window/setExpendHeight"
        | "window/getWindowType"
        | "window/findInPage"
        | "window/stopFindInPage"
        | "system/getPath"
        | "system/getPathForFile"
        | "system/getFileIcon"
        | "system/getAppName"
        | "system/getAppVersion"
        | "system/getNativeId"
        | "system/isDev"
        | "system/isMacOs"
        | "system/isWindows"
        | "system/isLinux"
        | "system/isDarkColors"
        | "system/getThemeInfo"
        | "system/screenCapture"
        | "system/simulateKeyboardTap"
        | "system/simulateMouseMove"
        | "system/simulateMouseClick"
        | "system/readCurrentBrowserUrl"
        | "system/readCurrentFolderPath"
        | "display/getPrimaryDisplay"
        | "display/getAllDisplays"
        | "display/getCursorScreenPoint"
        | "display/getDisplayNearestPoint"
        | "display/getDisplayMatching"
        | "display/dipToScreenPoint"
        | "display/screenToDipPoint"
        | "display/dipToScreenRect"
        | "display/screenToDipRect"
        | "features/getFeatures"
        | "features/setFeature"
        | "features/removeFeature"
        | "features/registerMainPush"
        | "features/mainPushResult"
        | "dialog/showOpenDialog"
        | "dialog/showSaveDialog"
        | "preload/invoke"
        | "preload/props" => NONE,
        // The HTTP bridge accepts any sub-op; the op prefix is the capability boundary.
        s if s.starts_with("http/") => NETWORK,
        _ => return None,
    })
}

pub(crate) fn now_unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

const CURATED_BUILTIN_ORDER: &[&str] = &[
    "clipboard-history",
    "translation",
    "terminal-launchpad",
    "dev-docs-reference",
    "json-codec",
    "timestamp-calc",
    "snipaste-legacy",
    "todo-legacy",
];

const POPULAR_MACOS_APPS: &[&str] = &[
    "Safari",
    "Google Chrome",
    "Visual Studio Code",
    "ZTools",
    "Terminal",
    "iTerm",
    "Warp",
    "ChatGPT",
    "Antigravity",
    "Figma",
    "Lark",
    "WeChat",
    "Slack",
    "Finder",
    "Calculator",
    "Notes",
    "System Settings",
    "Activity Monitor",
    "Calendar",
    "Mail",
    "Messages",
    "Photos",
    "Music",
    "Preview",
    "TextEdit",
    "Shortcuts",
    "Xcode",
    "Cursor",
    "Firefox",
    "Microsoft Edge",
    "Obsidian",
    "Notion",
    "Screenshot",
    "Disk Utility",
    "Console",
];

fn classify_plugin_kind(plugin: &LoadedPlugin) -> &'static str {
    if plugin.tier == PluginRuntimeTier::RustWasm
        || (plugin.wasm_entry.is_some() && plugin.main.is_none())
    {
        "wasm"
    } else if plugin.main.is_some() {
        "plugin"
    } else if plugin.preload.is_some() {
        "list"
    } else {
        "plugin"
    }
}

fn plugin_primary_hit<F>(
    plugin: &LoadedPlugin,
    platform: &str,
    map_local_icon: &mut F,
) -> Option<LauncherHit>
where
    F: FnMut(&Path) -> Option<String>,
{
    let entry = plugin
        .to_feature_entries_with_icon_mapper(Some(platform), map_local_icon)
        .into_iter()
        .next()?;
    let label = if entry.label.trim().is_empty() {
        plugin.name.clone()
    } else {
        entry.label
    };
    let description = if entry.explain.trim().is_empty() {
        plugin
            .description
            .clone()
            .unwrap_or_else(|| plugin.name.clone())
    } else {
        entry.explain
    };
    Some(
        LauncherHit::new(entry.code, &plugin.id, label, 0, "featured")
            .with_plugin_name(&plugin.name)
            .with_description(&description)
            .with_icon(entry.icon)
            .with_kind(Some(classify_plugin_kind(plugin).to_string()))
            .with_confidence(1.0)
            .with_explain(description)
            .with_target_path(Some(plugin.root_dir.to_string_lossy().into_owned())),
    )
}

fn popular_app_rank(app: &LauncherApp) -> usize {
    POPULAR_MACOS_APPS
        .iter()
        .position(|candidate| {
            app.name.eq_ignore_ascii_case(candidate)
                || app
                    .aliases
                    .iter()
                    .any(|alias| alias.eq_ignore_ascii_case(candidate))
        })
        .unwrap_or(usize::MAX)
}
