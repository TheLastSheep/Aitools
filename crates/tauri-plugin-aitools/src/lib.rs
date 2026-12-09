//! `tauri-plugin-aitools` — Integrates core, native, AI, JS bridge, and Wasm host into Tauri v2 (`SPEC-000`, `SPEC-004`, `SPEC-006`, `SPEC-015`, `SPEC-016`).

#[cfg(any(test, feature = "hidden-window-fixture"))]
mod companion_native_text;
#[cfg(any(test, feature = "hidden-window-fixture"))]
mod companion_text_launch;
#[cfg(feature = "hidden-window-fixture")]
#[doc(hidden)]
pub use companion_native_text::{NativeRoute, NativeSelection, NativeText};
mod launcher_files;
mod launcher_image;
mod launcher_ipc;
mod launcher_paste;
#[cfg(test)]
mod launcher_regressions;
mod launcher_search;
#[cfg(test)]
mod launcher_search_tests;
mod lazy_wasm_host;
mod legacy_file_dialog;
mod list_mode;
mod main_push;
mod main_push_page;
mod plugin_catalog;
mod plugin_enablement;
mod plugin_launch;
#[cfg(test)]
mod plugin_management_tests;
mod plugin_scan;
mod plugin_source;
#[cfg(test)]
mod plugin_source_tests;
mod plugin_window;
pub mod protocols;
pub mod session;
mod session_ops;
mod sync_dialog_dispatch;
#[cfg(test)]
mod sync_surface_tests;

#[cfg(feature = "hidden-window-fixture")]
pub use plugin_window::hide_plugin_windows_for_fixture;
use plugin_window::open_plugin_window;
pub use plugin_window::{build_plugin_window, build_plugin_window_with_props};

use std::collections::HashMap;
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, RwLock};

use aitools_ai::approval::{HitlBroker, HitlRun};
use aitools_ai::broker::{ModelBroker, ModelProfile, ModelProfileKind, ProviderKind};
use aitools_ai::context_fusion::{suggest_zero_query_actions, ContextEnvelope, QuickAgentAction};
use aitools_ai::hitl::PolicyGuard;
#[cfg(test)]
use aitools_ai::launcher::evaluate_launcher_input;
#[cfg(test)]
use aitools_ai::launcher::LauncherDecision;
use aitools_ai::planner::{
    execute_agent_prompt, execute_dag, AgentPromptChip, AgentPromptRequest, AgentStreamEvent,
    AgentTurnResult, DagEvent, DagPlan, HitlResolution,
};
use aitools_ai::registry::ToolRegistry;
use aitools_core::{
    Document, FeatureEntry, FeatureSearchIndex, PluginDataQuery, PluginDataRemove,
    PluginDataWriteResult, StorageEngine,
};
use aitools_js_bridge::{
    invoke_preload_list_feature, CallbackTable, JsBridgeHost, ListPushEvent, ListPushSink,
};
use aitools_native::context::{ClipboardProvider, SystemClipboard};
use aitools_telemetry::{LogRecord, TelemetryHandle};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use tauri::http::{header::CONTENT_TYPE, Response};
use tauri::ipc::Channel;
use tauri::plugin::{Builder as PluginBuilder, TauriPlugin};
use tauri::{AppHandle, Emitter, Manager, Runtime};
use tauri_plugin_notification::NotificationExt;
use tauri_plugin_opener::OpenerExt;
use thiserror::Error;

#[cfg(test)]
use crate::protocols::handle_sync_request_with_session;
use crate::protocols::{
    handle_plugin_asset_request, FaultInjectionConfig, PluginMountRegistry, ProtocolReply,
};
pub use crate::session::{
    DshPreloadSummary, HomeSectionsResponse, HostWindowController, KeychainApiKeyProvider,
    LaunchResult, LauncherItemRef, LauncherStateMutation, ListSearchResponse, NoopWindowController,
    PluginSessionManager, PluginWindowSpec, PreloadPluginStatus, SelectListResult,
    SessionDependencies, SyncZtoolsResult,
};

/// Notification payload key carrying the plugin's `clickFeatureCode` (`SPEC-015-R6i`).
const NOTIFICATION_CLICK_CODE_KEY: &str = "aitools.clickFeatureCode";
/// Upper bound on the notification-id → click-feature fallback table.
const MAX_NOTIFICATION_CLICK_ENTRIES: usize = 64;

/// Monotonic identifier assigned to each host notification so a click can be correlated.
static NOTIFICATION_ID_SEQ: AtomicI32 = AtomicI32::new(1);
/// Fallback correlation table for platforms that report a click without the notification payload.
static NOTIFICATION_CLICK_FEATURES: std::sync::LazyLock<Mutex<HashMap<i32, String>>> =
    std::sync::LazyLock::new(|| Mutex::new(HashMap::new()));

/// Errors returned by public `tauri-plugin-aitools` setup and window builders.
#[derive(Debug, Error)]
#[non_exhaustive]
pub enum PluginError {
    /// Core storage, search index, or manifest failure.
    #[error("core error: {0}")]
    Core(#[from] aitools_core::AitoolsError),

    /// Native OS integration or catalog failure.
    #[error("native error: {0}")]
    Native(#[from] aitools_native::NativeError),

    /// Sandboxed Wasmtime host initialization or execution failure.
    #[error("wasm host error: {0}")]
    Wasm(#[from] aitools_wasm_host::WasmHostError),

    /// Filesystem or I/O failure.
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),

    /// JSON serialization or deserialization failure.
    #[error("serialization error: {0}")]
    Json(#[from] serde_json::Error),

    /// HTTP client construction or transport failure.
    #[error("http error: {0}")]
    Http(#[from] reqwest::Error),

    /// Underlying Tauri runtime or window creation failure.
    #[error("tauri error: {0}")]
    Tauri(#[from] tauri::Error),

    /// Plugin custom-protocol URL could not be constructed or parsed safely.
    #[error("invalid plugin URL `{url}`: {reason}")]
    InvalidPluginUrl {
        /// The raw URL string that failed validation.
        url: String,
        /// Reason the URL was rejected.
        reason: String,
    },

    /// Invalid input or empty identifier rejected before mutating state.
    #[error("invalid argument: {0}")]
    InvalidInput(String),

    /// Requested plugin, app, or session could not be found.
    #[error("not found: {0}")]
    NotFound(String),

    /// Internal synchronization lock was poisoned.
    #[error("state lock poisoned: {0}")]
    LockPoisoned(&'static str),

    /// Preload session or Wasm plugin execution failure.
    #[error("runtime execution error: {0}")]
    Execution(String),

    /// Host window, notification, opener, or dialog backend failure.
    #[error("host window error: {0}")]
    HostWindow(String),

    /// LMDB persistence conflict or write error returned by storage engine.
    #[error("storage persistence error: {0}")]
    Persistence(String),
}

/// Convenience result alias for `tauri-plugin-aitools` operations.
pub type Result<T> = std::result::Result<T, PluginError>;

/// Shared desktop runtime state managed by `tauri-plugin-aitools`.
pub struct AitoolsState {
    /// LMDB-backed persistent storage engine.
    pub storage: Arc<StorageEngine>,
    /// Optional structured telemetry handle for diagnostics.
    pub telemetry: Option<Arc<TelemetryHandle>>,
    /// Registry mapping plugin IDs to canonicalized asset directories.
    pub mounts: PluginMountRegistry,
    /// Hybrid Pinyin and fuzzy feature search index.
    pub search_index: Arc<RwLock<FeatureSearchIndex>>,
    /// Table of active streaming list callbacks for legacy preload features.
    pub callback_table: CallbackTable,
    /// QuickJS-backed host for legacy Tier 1 preload plugins.
    pub js_bridge: Mutex<JsBridgeHost>,
    /// Registry of built-in and plugin-provided agent tools.
    pub tool_registry: RwLock<ToolRegistry>,
    /// Centralized multi-provider AI model & quota broker.
    pub model_broker: Arc<RwLock<ModelBroker>>,
    /// Broker coordinating pending HITL confirmations per run (`SPEC-007-R7a`).
    pub hitl_broker: Arc<HitlBroker>,
    /// Single active desktop agent run slot (`SPEC-016-R6b`).
    pub(crate) agent_run: Arc<AgentRunSlots>,
    /// Runtime DSH fault injection toggles.
    pub faults: Arc<Mutex<FaultInjectionConfig>>,
    /// Most recent pre-focus context captured on global wake.
    pub latest_context: Mutex<Option<ContextEnvelope>>,
    /// Shared HTTP client reused across Keychain AI calls and preload fetch bridges.
    pub http_client: reqwest::Client,
    /// Coordinates loaded ZTools/built-in plugins, 3-tier preloads, and OS bridges.
    pub sessions: Arc<PluginSessionManager>,
    /// Manual guard suppressing focus-loss auto-hide during window drag/modal state (`SPEC-016-R3`).
    pub focus_hide_suppressed: Arc<AtomicBool>,
}

impl fmt::Debug for AitoolsState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AitoolsState")
            .field("has_telemetry", &self.telemetry.is_some())
            .field("mounts", &self.mounts)
            .finish_non_exhaustive()
    }
}

const _: () = {
    const fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<AitoolsState>();
};

impl AitoolsState {
    /// Initializes a new [`AitoolsState`] backed by LMDB at `db_dir`.
    ///
    /// # Errors
    ///
    /// Returns [`PluginError::Core`] if opening the LMDB environment or building the search index
    /// fails. Wasmtime is initialized separately on the first Tier 3 launch.
    pub fn open(
        db_dir: impl AsRef<Path>,
        telemetry: Option<Arc<TelemetryHandle>>,
        initial_features: &[FeatureEntry],
    ) -> Result<Self> {
        let db_path = db_dir.as_ref();
        let storage = Arc::new(StorageEngine::open(db_path)?);
        let search_index = Arc::new(RwLock::new(FeatureSearchIndex::try_build(
            initial_features,
        )?));
        let mounts = PluginMountRegistry::new();
        let default_icon_cache = if db_path.file_name().is_some_and(|n| n == "lmdb") {
            db_path.parent().unwrap_or(db_path).join("icon-cache")
        } else {
            db_path.join("icon-cache")
        };
        mounts.set_icon_cache_dir(default_icon_cache);
        let mut default_broker = ModelBroker::new();
        default_broker.register_profile(ModelProfile {
            kind: ModelProfileKind::Fast,
            provider: ProviderKind::OpenAiCompatible,
            base_url: std::env::var("AITOOLS_OPENAI_BASE_URL")
                .unwrap_or_else(|_| "https://api.openai.com/v1".to_string()),
            model: std::env::var("AITOOLS_FAST_MODEL")
                .unwrap_or_else(|_| "gpt-4o-mini".to_string()),
            keychain_account: "aitools.ai.fast".to_string(),
        });
        default_broker.register_profile(ModelProfile {
            kind: ModelProfileKind::Balanced,
            provider: ProviderKind::OpenAiCompatible,
            base_url: std::env::var("AITOOLS_OPENAI_BASE_URL")
                .unwrap_or_else(|_| "https://api.openai.com/v1".to_string()),
            model: std::env::var("AITOOLS_BALANCED_MODEL").unwrap_or_else(|_| "gpt-4o".to_string()),
            keychain_account: "aitools.ai.balanced".to_string(),
        });
        default_broker.register_profile(ModelProfile {
            kind: ModelProfileKind::Deep,
            provider: ProviderKind::Anthropic,
            base_url: std::env::var("AITOOLS_ANTHROPIC_BASE_URL")
                .unwrap_or_else(|_| "https://api.anthropic.com".to_string()),
            model: std::env::var("AITOOLS_DEEP_MODEL")
                .unwrap_or_else(|_| "claude-3-5-sonnet-latest".to_string()),
            keychain_account: "aitools.ai.deep".to_string(),
        });
        let model_broker = Arc::new(RwLock::new(default_broker));
        let faults = Arc::new(Mutex::new(FaultInjectionConfig::default()));

        let mut builtins = ToolRegistry::new();
        builtins.register_builtin_os_defaults();
        let mut registry = ToolRegistry::new();
        // Advertise only capabilities wired to the desktop dispatcher (SPEC-016-R6a).
        for name in ["os.clipboard.read", "os.files.find"] {
            if let Some(tool) = builtins.get(name) {
                registry.register(tool.clone());
            }
        }

        let http_client = reqwest::Client::builder()
            .timeout(std::time::Duration::from_secs(60))
            .build()?;

        let sessions = PluginSessionManager::try_new(SessionDependencies {
            storage: Arc::clone(&storage),
            telemetry: telemetry.clone(),
            mounts: mounts.clone(),
            search_index: Arc::clone(&search_index),
            model_broker: Arc::clone(&model_broker),
            faults: Arc::clone(&faults),
            initial_features,
        })?;

        Ok(Self {
            storage,
            telemetry,
            mounts,
            search_index,
            callback_table: CallbackTable::new(),
            js_bridge: Mutex::new(JsBridgeHost::new()),
            tool_registry: RwLock::new(registry),
            model_broker,
            hitl_broker: Arc::new(HitlBroker::new()),
            agent_run: Arc::new(AgentRunSlots::default()),
            faults,
            latest_context: Mutex::new(None),
            http_client,
            sessions,
            focus_hide_suppressed: Arc::new(AtomicBool::new(false)),
        })
    }

    /// Attaches a live Tauri [`AppHandle`] so plugin windows, notifications, dialogs, and shell openers run natively.
    pub fn attach_app_handle<R: Runtime>(&self, app: AppHandle<R>) {
        self.sessions
            .set_app_version(app.package_info().version.to_string());
        self.sessions
            .set_window_controller(Arc::new(TauriHostController { app: app.clone() }));
        self.register_notification_click_handler(&app);
    }

    /// Routes a click on one of the host's notifications to its plugin `clickFeatureCode`
    /// (`SPEC-015-R6i`). The action handler is global to the host; it ignores non-`tap` actions and
    /// launches only when a feature code was recorded for that notification.
    fn register_notification_click_handler<R: Runtime>(&self, app: &AppHandle<R>) {
        let sessions = Arc::clone(&self.sessions);
        let result = app.notification().on_action(move |action| {
            if action.action_id() != "tap" {
                return;
            }
            let Some(notification) = action.notification() else {
                return;
            };
            let id = notification.id();
            let code = notification
                .extra()
                .get(NOTIFICATION_CLICK_CODE_KEY)
                .and_then(Value::as_str)
                .map(ToString::to_string)
                .or_else(|| {
                    NOTIFICATION_CLICK_FEATURES
                        .lock()
                        .ok()
                        .and_then(|mut map| map.remove(&id))
                });
            let Some(code) = code else {
                return;
            };
            let sessions = Arc::clone(&sessions);
            tauri::async_runtime::spawn_blocking(move || {
                if let Some((plugin_id, feature)) = sessions.find_redirect_target(&code) {
                    if let Err(err) = sessions.launch_item(&feature, &plugin_id, "", None, None, None)
                    {
                        tracing::warn!(%err, %plugin_id, %feature, "notification click launch failed");
                    }
                }
            });
        });
        if let Err(err) = result {
            tracing::warn!(%err, "failed to register notification click handler");
        }
    }

    /// Returns `true` when focus-loss auto-hide on the main launcher window should be suppressed (`SPEC-016-R3`).
    ///
    /// A live approval counts as focus-relevant state even when the run forgot to set the
    /// manual flag, so the pending set of the broker is the authority and the manual flag is
    /// only an extra reason (`SPEC-016-R6b`). Deriving it this way means a dropped run cannot
    /// leave the window hiding while a card is still on screen.
    #[must_use]
    pub fn is_focus_hide_suppressed(&self) -> bool {
        self.hitl_broker.has_pending() || self.focus_hide_suppressed.load(Ordering::Relaxed)
    }

    /// Updates manual focus-loss hide suppression (e.g. during active drag/dialog state).
    pub fn set_focus_hide_suppressed(&self, suppressed: bool) {
        self.focus_hide_suppressed
            .store(suppressed, Ordering::Relaxed);
    }
}

/// Counts the holders of the single active agent run slot, so a second request is refused
/// instead of queued (`SPEC-016-R6b`).
///
/// The count is deliberately greater than one while a single logical run is alive: the
/// command future holds one slot and each [`AgentRunLease`] handed to `spawn_blocking` holds
/// another. The slot frees when the last holder drops, which is the point where no host-side
/// OS effect of that run can still land.
#[derive(Debug, Default)]
struct AgentRunSlots(AtomicUsize);

impl AgentRunSlots {
    /// Takes the run slot, or returns `None` when another run is already live.
    fn try_acquire(self: &Arc<Self>) -> Option<AgentRunLease> {
        self.0
            .compare_exchange(0, 1, Ordering::Acquire, Ordering::Relaxed)
            .is_ok()
            .then(|| AgentRunLease {
                slots: Arc::clone(self),
            })
    }

    /// Registers an additional holder for the run that is already active.
    fn hold(self: &Arc<Self>) -> AgentRunLease {
        self.0.fetch_add(1, Ordering::AcqRel);
        AgentRunLease {
            slots: Arc::clone(self),
        }
    }
}

/// One holder of the active agent run slot. Deliberately not `Clone`: code that hands the run
/// to another task must call [`AgentRunSlots::hold`] so the extra owner is recorded instead of
/// pretending a single owner moved twice.
struct AgentRunLease {
    slots: Arc<AgentRunSlots>,
}

impl Drop for AgentRunLease {
    fn drop(&mut self) {
        // `checked_sub` keeps an accounting mistake from wrapping the counter to a huge value,
        // which would wedge the host: every later request would read the run slot as busy.
        let outcome = self
            .slots
            .0
            .try_update(Ordering::AcqRel, Ordering::Acquire, |count| {
                count.checked_sub(1)
            });
        debug_assert!(
            outcome.is_ok(),
            "an agent run lease was dropped more times than it was held"
        );
    }
}

struct TauriHostController<R: Runtime> {
    app: AppHandle<R>,
}

impl<R: Runtime> HostWindowController for TauriHostController<R> {
    fn open_plugin_window(&self, spec: PluginWindowSpec<'_>) -> Result<String> {
        let win = open_plugin_window(
            &self.app,
            spec.plugin_id,
            spec.entry_path,
            spec.title,
            spec.width,
            spec.height,
            spec.exported_props,
            spec.init_action,
        )?;
        plugin_window::present_plugin_window(&self.app, &win);
        Ok(win.label().to_string())
    }

    fn close_plugin_window(&self, plugin_id: &str) -> Result<()> {
        let label = format!("plugin-{plugin_id}");
        if let Some(win) = self.app.get_webview_window(&label) {
            win.close()?;
        }
        Ok(())
    }

    fn hide_main_window(&self) -> Result<()> {
        if let Some(win) = self.app.get_webview_window("main") {
            win.hide()?;
        }
        Ok(())
    }

    fn show_main_window(&self) -> Result<()> {
        if let Some(win) = self.app.get_webview_window("main") {
            win.show()?;
            win.set_focus()?;
        }
        Ok(())
    }

    fn set_expand_height(&self, height: f64) -> Result<()> {
        if let Some(win) = self.app.get_webview_window("main") {
            let clamped_h = if height.is_finite() {
                height.clamp(58.0, 594.0)
            } else {
                58.0
            };
            let anchor_pos = win.outer_position().ok();
            let _ = win.set_size(tauri::Size::Logical(tauri::LogicalSize::new(
                800.0, clamped_h,
            )));
            if let Some(pos) = anchor_pos {
                let _ = win.set_position(pos);
            }
        }
        Ok(())
    }

    fn emit_event(&self, event: &str, payload: Value) {
        let _ = self.app.emit(event, payload);
    }

    fn has_plugin_window(&self, plugin_id: &str) -> bool {
        self.app
            .get_webview_window(&format!("plugin-{plugin_id}"))
            .is_some()
    }

    fn open_hidden_plugin_window(&self, spec: PluginWindowSpec<'_>) -> Result<()> {
        plugin_window::open_hidden_plugin_window(
            &self.app,
            spec.plugin_id,
            spec.entry_path,
            spec.title,
            spec.width,
            spec.height,
            spec.exported_props,
        )
    }

    fn eval_plugin_script(&self, plugin_id: &str, script: &str) -> bool {
        self.app
            .get_webview_window(&format!("plugin-{plugin_id}"))
            .is_some_and(|win| win.eval(script).is_ok())
    }

    fn eval_plugin_lifecycle(&self, plugin_id: &str, event: &str, arg1: Value, arg2: Value) {
        let label = format!("plugin-{plugin_id}");
        if let Some(win) = self.app.get_webview_window(&label) {
            let ev_json = serde_json::to_string(event).unwrap_or_else(|_| "\"\"".to_string());
            let a1_json = serde_json::to_string(&arg1).unwrap_or_else(|_| "null".to_string());
            let a2_json = serde_json::to_string(&arg2).unwrap_or_else(|_| "null".to_string());
            let script = format!(
                "if (typeof globalThis.__aitools_dispatch_lifecycle__ === 'function') {{ globalThis.__aitools_dispatch_lifecycle__({ev_json}, {a1_json}, {a2_json}); }}"
            );
            let _ = win.eval(&script);
        }
    }

    fn show_notification(
        &self,
        title: &str,
        body: &str,
        click_feature_code: Option<&str>,
    ) -> Result<()> {
        let id = NOTIFICATION_ID_SEQ.fetch_add(1, Ordering::Relaxed);
        let mut builder = self
            .app
            .notification()
            .builder()
            .id(id)
            .title(title)
            .body(body);
        if let Some(code) = click_feature_code.filter(|code| !code.trim().is_empty()) {
            builder = builder.extra(NOTIFICATION_CLICK_CODE_KEY, code);
            if let Ok(mut map) = NOTIFICATION_CLICK_FEATURES.lock() {
                map.insert(id, code.to_string());
                while map.len() > MAX_NOTIFICATION_CLICK_ENTRIES {
                    let Some(oldest) = map.keys().min().copied() else {
                        break;
                    };
                    map.remove(&oldest);
                }
            }
        }
        builder
            .show()
            .map_err(|e| PluginError::HostWindow(e.to_string()))
    }

    fn open_external(&self, url: &str) -> Result<()> {
        self.app
            .opener()
            .open_url(url, None::<&str>)
            .map_err(|e| PluginError::HostWindow(e.to_string()))
    }

    fn open_path(&self, path: &str) -> Result<()> {
        self.app
            .opener()
            .open_path(path, None::<&str>)
            .map_err(|e| PluginError::HostWindow(e.to_string()))
    }

    fn show_item_in_folder(&self, path: &str) -> Result<()> {
        self.app
            .opener()
            .reveal_item_in_dir(path)
            .map_err(|e| PluginError::HostWindow(e.to_string()))
    }

    fn beep(&self) {
        #[cfg(target_os = "macos")]
        {
            let _ = std::process::Command::new("afplay")
                .arg("/System/Library/Sounds/Tink.aiff")
                .spawn();
        }
    }

    fn show_open_dialog(&self, options: &Value) -> Result<Option<Vec<String>>> {
        Ok(legacy_file_dialog::open(&self.app, options))
    }

    fn show_save_dialog(&self, options: &Value) -> Result<Option<String>> {
        Ok(legacy_file_dialog::save(&self.app, options))
    }
}

struct ChannelListSink {
    channel: Channel<ListPushEvent>,
}

impl ListPushSink for ChannelListSink {
    fn push_list(&self, event: ListPushEvent) {
        let _ = self.channel.send(event);
    }
}

/// Structured frontend log entry forwarded to DSH telemetry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FrontendLogPayload {
    /// Severity level (for example, `"info"`, `"warn"`, or `"error"`).
    pub level: String,
    /// Origin component or module emitting the log.
    pub source: String,
    /// Optional plugin identifier associated with the log entry.
    pub plugin_id: Option<String>,
    /// Optional trace correlation identifier.
    pub trace_id: Option<String>,
    /// Human-readable log message.
    pub msg: String,
    /// Additional structured key-value fields.
    #[serde(default)]
    pub fields: Map<String, Value>,
}

#[tauri::command]
fn featured_home_items<R: Runtime>(
    limit: Option<usize>,
    webview: tauri::Webview<R>,
    state: tauri::State<'_, AitoolsState>,
) -> std::result::Result<Vec<aitools_ai::launcher::LauncherHit>, String> {
    ensure_host_webview(webview.label())?;
    let clamped = limit.unwrap_or(27).clamp(1, 54);
    Ok(state.sessions.featured_home_items(clamped))
}

#[tauri::command]
fn launcher_home_sections<R: Runtime>(
    limit: Option<usize>,
    webview: tauri::Webview<R>,
    state: tauri::State<'_, AitoolsState>,
) -> std::result::Result<HomeSectionsResponse, String> {
    ensure_host_webview(webview.label())?;
    state
        .sessions
        .launcher_home_sections(limit)
        .map_err(|e| e.to_string())
}

#[tauri::command]
fn launcher_mutate_state<R: Runtime>(
    mutation: LauncherStateMutation,
    webview: tauri::Webview<R>,
    state: tauri::State<'_, AitoolsState>,
) -> std::result::Result<HomeSectionsResponse, String> {
    ensure_host_webview(webview.label())?;
    state
        .sessions
        .launcher_mutate_state(mutation)
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn reveal_in_finder<R: Runtime>(
    plugin_id: String,
    feature_code: String,
    webview: tauri::Webview<R>,
    state: tauri::State<'_, AitoolsState>,
) -> std::result::Result<bool, String> {
    ensure_host_webview(webview.label())?;
    let sessions = Arc::clone(&state.sessions);
    tauri::async_runtime::spawn_blocking(move || {
        sessions
            .reveal_in_finder(&plugin_id, &feature_code)
            .map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| format!("reveal task failed: {e}"))?
}

#[tauri::command]
#[expect(
    clippy::too_many_arguments,
    reason = "Tauri IPC command parameters map directly to flat JSON invoke keys"
)]
async fn search_list_mode<R: Runtime>(
    session_id: String,
    plugin_id: String,
    feature_code: String,
    query: String,
    trace_id: Option<String>,
    on_list_event: Channel<ListPushEvent>,
    webview: tauri::Webview<R>,
    state: tauri::State<'_, AitoolsState>,
) -> std::result::Result<ListSearchResponse, String> {
    ensure_host_webview(webview.label())?;
    let _ = trace_id;
    // SPEC-016-R2i: the session lookup and list-push sink creation must not run on Tauri's
    // synchronous command dispatch; the host guard above already ran.
    let sessions = Arc::clone(&state.sessions);
    tauri::async_runtime::spawn_blocking(move || {
        let sink: Arc<dyn ListPushSink> = Arc::new(ChannelListSink {
            channel: on_list_event,
        });
        sessions
            .search_list_mode(&session_id, &plugin_id, &feature_code, &query, Some(sink))
            .map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| format!("list search task failed: {e}"))?
}

#[tauri::command]
#[expect(
    clippy::too_many_arguments,
    reason = "Tauri IPC command parameters map directly to flat JSON invoke keys"
)]
fn select_list_item<R: Runtime>(
    session_id: String,
    plugin_id: String,
    feature_code: String,
    item: Value,
    index: usize,
    trace_id: Option<String>,
    webview: tauri::Webview<R>,
    state: tauri::State<'_, AitoolsState>,
) -> std::result::Result<SelectListResult, String> {
    ensure_host_webview(webview.label())?;
    let _ = trace_id;
    state
        .sessions
        .select_list_item(&session_id, &plugin_id, &feature_code, item, index)
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn sync_ztools_dir<R: Runtime>(
    dir_path: Option<String>,
    trace_id: Option<String>,
    webview: tauri::Webview<R>,
    state: tauri::State<'_, AitoolsState>,
) -> std::result::Result<SyncZtoolsResult, String> {
    ensure_host_webview(webview.label())?;
    let target = match dir_path.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        Some(p) => PathBuf::from(p),
        None => dirs::home_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join(".aitools")
            .join("plugins")
            .join("ztools"),
    };
    let sessions = Arc::clone(&state.sessions);
    let trace_id = trace_id.unwrap_or_else(|| "plugin-scan-0".to_owned());
    tauri::async_runtime::spawn_blocking(move || {
        plugin_scan::scan_with_trace(&sessions, &target, &trace_id)
    })
    .await
    .map_err(|err| format!("plugin scan task failed: {err}"))
}

#[tauri::command]
fn dsh_preload_status<R: Runtime>(
    webview: tauri::Webview<R>,
    state: tauri::State<'_, AitoolsState>,
) -> std::result::Result<DshPreloadSummary, String> {
    ensure_host_webview(webview.label())?;
    Ok(state.sessions.preload_status_summary())
}

#[tauri::command]
fn zero_query_suggestions<R: Runtime>(
    webview: tauri::Webview<R>,
    state: tauri::State<'_, AitoolsState>,
) -> std::result::Result<Vec<QuickAgentAction>, String> {
    ensure_host_webview(webview.label())?;
    let envelope = state
        .latest_context
        .lock()
        .map_err(|_| "context lock poisoned".to_string())?
        .clone()
        .unwrap_or_default();
    Ok(suggest_zero_query_actions(&envelope))
}

/// Builds the shared desktop dispatcher without blocking async workers (SPEC-016-R6a).
///
/// Only read-only OS work is supported. Cancelling the DAG wrapper stops waiting, but
/// does not prove that a queued or running blocking OS read stopped. There is no
/// rollback or strict wall-clock cancellation guarantee for the underlying read.
///
/// Every tool call takes an extra holder on `slots`, so the agent run stays owned until the
/// OS effect it started has actually landed (`SPEC-016-R6b`).
fn build_tool_executor(
    slots: Arc<AgentRunSlots>,
) -> impl Fn(String, Value) -> aitools_ai::planner::ToolExecFuture + Send + Sync + 'static {
    move |tool_name, args| {
        let held = slots.hold();
        Box::pin(async move {
            tokio::task::spawn_blocking(move || {
                let outcome = execute_host_tool(&tool_name, args);
                // Release after the read returns; before that the effect is still in flight.
                drop(held);
                outcome
            })
            .await
            .map_err(|err| aitools_ai::AiError::Provider(format!("host tool task failed: {err}")))?
        })
    }
}

fn execute_host_tool(
    tool_name: &str,
    args: Value,
) -> std::result::Result<Value, aitools_ai::AiError> {
    match tool_name {
        "os.clipboard.read" => {
            let text = SystemClipboard
                .get_text()
                .map_err(|err| aitools_ai::AiError::Provider(format!("os.clipboard.read: {err}")))?
                .unwrap_or_default();
            Ok(json!({ "text": text }))
        }
        "os.files.find" => {
            let query = args
                .get("pattern")
                .or_else(|| args.get("query"))
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_ascii_lowercase();
            let root = args
                .get("root")
                .and_then(Value::as_str)
                .map(PathBuf::from)
                .or_else(dirs::home_dir)
                .unwrap_or_else(|| PathBuf::from("."));
            let mut matches = Vec::new();
            let entries = std::fs::read_dir(&root).map_err(|err| {
                aitools_ai::AiError::Provider(format!(
                    "os.files.find: read directory failed: {err}"
                ))
            })?;
            for entry in entries.take(200) {
                let entry = entry.map_err(|err| {
                    aitools_ai::AiError::Provider(format!(
                        "os.files.find: directory entry failed: {err}"
                    ))
                })?;
                let path = entry.path();
                let name = entry.file_name().to_string_lossy().to_string();
                if name.starts_with('.') {
                    continue;
                }
                if query.is_empty() || name.to_ascii_lowercase().contains(&query) {
                    matches.push(path.to_string_lossy().to_string());
                    if matches.len() >= 25 {
                        break;
                    }
                }
            }
            Ok(json!({ "root": root.to_string_lossy(), "matches": matches }))
        }
        "os.shell.run" => Err(aitools_ai::AiError::Provider(
            "unsupported_cancellation: os.shell.run requires a cancellable process executor".into(),
        )),
        _ => Err(aitools_ai::AiError::Provider(format!(
            "unsupported_tool: {tool_name}"
        ))),
    }
}

/// Opens one host agent run: takes the single active-run slot and creates a HITL run and a
/// policy guard owned by that run (`SPEC-016-R6b`).
///
/// The owner is `label`, which the caller reads from the invoking webview and the renderer
/// cannot supply, so approvals and session grants stay bound to the surface that asked for
/// them. A second request is refused rather than queued, which keeps two runs from sharing
/// either the approval stream or the policy decision history.
///
/// # Errors
///
/// Returns `"agent_run_busy"` while another run still holds the slot.
fn begin_agent_run(
    state: &AitoolsState,
    label: &str,
) -> std::result::Result<(AgentRunLease, HitlRun, Arc<PolicyGuard>), String> {
    let slot = state
        .agent_run
        .try_acquire()
        .ok_or_else(|| "agent_run_busy".to_string())?;
    Ok((
        slot,
        state.hitl_broker.begin_run(label),
        Arc::new(PolicyGuard::new()),
    ))
}

#[tauri::command]
async fn submit_agent_prompt<R: Runtime>(
    prompt: String,
    trace_id: String,
    chips: Vec<AgentPromptChip>,
    profile: Option<String>,
    on_event: Channel<AgentStreamMessage>,
    webview: tauri::Webview<R>,
    state: tauri::State<'_, AitoolsState>,
) -> std::result::Result<AgentTurnResult, String> {
    ensure_host_webview(webview.label())?;
    let faults = state
        .faults
        .lock()
        .map_err(|_| "fault lock poisoned".to_string())?
        .clone();
    if faults.inject_llm_stream_abort {
        return Err("DSH fault injected: LLM stream aborted".to_string());
    }

    let (_run_slot, hitl_run, policy_guard) = begin_agent_run(&state, webview.label())?;
    let run_id = hitl_run.id().to_owned();
    let broker_snapshot = state
        .model_broker
        .read()
        .map_err(|_| "model broker lock poisoned".to_string())?
        .clone();
    let registry_snapshot = state
        .tool_registry
        .read()
        .map_err(|_| "tool registry lock poisoned".to_string())?
        .clone();
    let executor = Arc::new(build_tool_executor(Arc::clone(&state.agent_run)));
    let profile_kind = ModelProfileKind::parse_lenient(profile.as_deref().unwrap_or("balanced"));
    let keys = KeychainApiKeyProvider;

    execute_agent_prompt(
        AgentPromptRequest {
            prompt: &prompt,
            trace_id: &trace_id,
            chips: &chips,
            profile: profile_kind,
        },
        &state.http_client,
        &broker_snapshot,
        &keys,
        &registry_snapshot,
        policy_guard,
        &hitl_run,
        move |ev| {
            let _ = on_event.send(AgentStreamMessage {
                run_id: run_id.clone(),
                event: ev,
            });
        },
        executor,
    )
    .await
    .map_err(|e| e.to_string())
}

/// One prompt-stream frame: the run that produced it plus the event (`SPEC-016-R6b`).
///
/// The envelope lets the renderer drop late frames of an abandoned run instead of applying
/// them to the next turn. DAG frames need no envelope because `DagEvent::HitlSuspended`
/// already names its run.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct AgentStreamMessage {
    /// Identifier of the agent run that emitted `event`.
    pub run_id: String,
    /// Streamed planner event.
    pub event: AgentStreamEvent,
}

#[tauri::command]
async fn run_agent_dag<R: Runtime>(
    plan: DagPlan,
    on_event: Channel<DagEvent>,
    webview: tauri::Webview<R>,
    state: tauri::State<'_, AitoolsState>,
) -> std::result::Result<HashMapStringValue, String> {
    ensure_host_webview(webview.label())?;
    let faults = state
        .faults
        .lock()
        .map_err(|_| "fault lock poisoned".to_string())?
        .clone();
    if faults.inject_llm_stream_abort {
        return Err("DSH fault injected: LLM stream aborted".to_string());
    }

    let (_run_slot, hitl_run, guard) = begin_agent_run(&state, webview.label())?;
    let executor = Arc::new(build_tool_executor(Arc::clone(&state.agent_run)));

    execute_dag(
        &plan,
        guard,
        &hitl_run,
        move |ev| {
            let _ = on_event.send(ev);
        },
        executor,
    )
    .await
    .map(HashMapStringValue)
    .map_err(|e| e.to_string())
}

/// Serializable map of executed DAG node outputs keyed by node ID.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(transparent)]
pub struct HashMapStringValue(std::collections::HashMap<String, Value>);

/// Answers one approval card, requiring all four identities to match a live registration.
///
/// The owner is the calling webview label, never a value from the renderer, so a guest cannot
/// answer a card raised for another owner (`SPEC-016-R6b`). A mismatch returns `false` and
/// consumes nothing; focus suppression follows the broker, so a rejected answer leaves the
/// live card protecting the window.
///
/// # Errors
///
/// Returns a `"forbidden (403): ..."` string when called from a `plugin-*` guest webview.
#[tauri::command]
fn resolve_hitl_step<R: Runtime>(
    run_id: String,
    node_id: String,
    approval_id: String,
    resolution: HitlResolution,
    webview: tauri::Webview<R>,
    state: tauri::State<'_, AitoolsState>,
) -> std::result::Result<bool, String> {
    ensure_host_webview(webview.label())?;
    Ok(state
        .hitl_broker
        .resolve(webview.label(), &run_id, &node_id, &approval_id, resolution))
}

#[tauri::command]
#[expect(
    clippy::too_many_arguments,
    reason = "Tauri IPC command parameters map directly to flat JSON invoke keys"
)]
fn invoke_legacy_list_feature<R: Runtime>(
    plugin_id: String,
    trace_id: String,
    preload_code: String,
    feature_code: String,
    action_payload: Value,
    search_query: Option<String>,
    channel: Channel<ListPushEvent>,
    webview: tauri::Webview<R>,
    state: tauri::State<'_, AitoolsState>,
) -> std::result::Result<u64, String> {
    ensure_host_webview(webview.label())?;
    let _permit = state
        .sessions
        .plugin_enablement
        .enter(&plugin_id)
        .map_err(|err| err.to_string())?;
    let sink = Arc::new(ChannelListSink { channel });
    let handle = invoke_preload_list_feature(
        &plugin_id,
        &trace_id,
        &preload_code,
        &feature_code,
        &action_payload,
        search_query.as_deref(),
        &state.callback_table,
        sink,
    )
    .map_err(|e| e.to_string())?;
    Ok(handle.as_u64())
}

#[tauri::command]
fn dsh_recent_logs<R: Runtime>(
    limit: usize,
    webview: tauri::Webview<R>,
    state: tauri::State<'_, AitoolsState>,
) -> std::result::Result<Vec<LogRecord>, String> {
    ensure_host_webview(webview.label())?;
    let Some(ref telemetry) = state.telemetry else {
        return Ok(Vec::new());
    };
    Ok(telemetry.recent_records(limit.min(500)))
}

#[tauri::command]
fn dsh_ingest_frontend_log<R: Runtime>(
    payload: FrontendLogPayload,
    webview: tauri::Webview<R>,
    state: tauri::State<'_, AitoolsState>,
) -> std::result::Result<(), String> {
    ensure_host_webview(webview.label())?;
    if let Some(ref telemetry) = state.telemetry {
        telemetry.ingest_external(
            &payload.level,
            &payload.source,
            payload.plugin_id,
            payload.trace_id,
            &payload.msg,
            payload.fields,
        );
    }
    Ok(())
}

#[tauri::command]
fn dsh_set_fault_injection<R: Runtime>(
    config: FaultInjectionConfig,
    webview: tauri::Webview<R>,
    state: tauri::State<'_, AitoolsState>,
) -> std::result::Result<FaultInjectionConfig, String> {
    ensure_host_webview(webview.label())?;
    let mut guard = state
        .faults
        .lock()
        .map_err(|_| "fault lock poisoned".to_string())?;
    *guard = config.clone();
    Ok(config)
}

/// Ensures a privileged host command cannot be invoked from any `plugin-*` guest webview (`SPEC-016-R4`).
///
/// # Errors
///
/// Returns a `"forbidden (403): ..."` string if `label` begins with `"plugin-"`.
pub fn ensure_host_webview(label: &str) -> std::result::Result<(), String> {
    if label.starts_with("plugin-") {
        return Err(format!(
            "forbidden (403): guest webview '{label}' is not permitted to invoke host commands"
        ));
    }
    Ok(())
}

fn plugin_id_from_label(label: &str) -> std::result::Result<&str, String> {
    label
        .strip_prefix("plugin-")
        .filter(|id| !id.is_empty())
        .ok_or_else(|| format!("forbidden (403): webview '{label}' is not a sandboxed plugin"))
}

fn sdk_db_get(
    storage: &StorageEngine,
    label: &str,
    id: &str,
) -> std::result::Result<Option<Document>, String> {
    let plugin_id = plugin_id_from_label(label)?;
    storage.get_doc(plugin_id, id).map_err(|e| e.to_string())
}

fn sdk_db_put(
    storage: &StorageEngine,
    label: &str,
    doc: Document,
) -> std::result::Result<PluginDataWriteResult, String> {
    let plugin_id = plugin_id_from_label(label)?;
    storage.put_doc(plugin_id, doc).map_err(|e| e.to_string())
}

fn sdk_db_remove(
    storage: &StorageEngine,
    label: &str,
    id: String,
    rev: Option<String>,
) -> std::result::Result<PluginDataWriteResult, String> {
    let plugin_id = plugin_id_from_label(label)?;
    let target = match rev {
        Some(r) => PluginDataRemove::Document(Document {
            id,
            rev: Some(r),
            data: json!({}),
        }),
        None => PluginDataRemove::Id(id),
    };
    storage
        .remove_doc(plugin_id, target)
        .map_err(|e| e.to_string())
}

fn sdk_db_all_docs(
    storage: &StorageEngine,
    label: &str,
    prefix: Option<String>,
) -> std::result::Result<Vec<Document>, String> {
    let plugin_id = plugin_id_from_label(label)?;
    let query = match prefix {
        Some(p) if !p.is_empty() => PluginDataQuery::Prefix(p),
        _ => PluginDataQuery::All,
    };
    storage
        .all_docs(plugin_id, query)
        .map_err(|e| e.to_string())
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SdkChatRequest {
    #[serde(default)]
    profile: Option<String>,
    #[serde(default)]
    system: Option<String>,
    prompt: String,
}

#[tauri::command]
fn db_get<R: Runtime>(
    id: String,
    webview: tauri::Webview<R>,
    state: tauri::State<'_, AitoolsState>,
) -> std::result::Result<Option<Document>, String> {
    sdk_db_get(&state.storage, webview.label(), &id)
}

#[tauri::command]
fn db_put<R: Runtime>(
    doc: Document,
    webview: tauri::Webview<R>,
    state: tauri::State<'_, AitoolsState>,
) -> std::result::Result<PluginDataWriteResult, String> {
    sdk_db_put(&state.storage, webview.label(), doc)
}

#[tauri::command]
fn db_remove<R: Runtime>(
    id: String,
    rev: Option<String>,
    webview: tauri::Webview<R>,
    state: tauri::State<'_, AitoolsState>,
) -> std::result::Result<PluginDataWriteResult, String> {
    sdk_db_remove(&state.storage, webview.label(), id, rev)
}

#[tauri::command]
fn db_all_docs<R: Runtime>(
    prefix: Option<String>,
    webview: tauri::Webview<R>,
    state: tauri::State<'_, AitoolsState>,
) -> std::result::Result<Vec<Document>, String> {
    sdk_db_all_docs(&state.storage, webview.label(), prefix)
}

#[tauri::command]
async fn ai_chat<R: Runtime>(
    request: SdkChatRequest,
    webview: tauri::Webview<R>,
    state: tauri::State<'_, AitoolsState>,
) -> std::result::Result<String, String> {
    let plugin_id = plugin_id_from_label(webview.label())?;
    let broker_snapshot = state
        .model_broker
        .read()
        .map_err(|_| "model broker lock poisoned".to_string())?
        .clone();
    let profile = ModelProfileKind::parse_lenient(request.profile.as_deref().unwrap_or("fast"));
    let keys = KeychainApiKeyProvider;
    let outcome = broker_snapshot
        .chat_text(
            &state.http_client,
            &keys,
            plugin_id,
            profile,
            request.system.as_deref(),
            &request.prompt,
            None,
        )
        .await
        .map_err(|e| e.to_string())?;
    Ok(outcome.content)
}

#[tauri::command]
async fn ai_embed<R: Runtime>(
    texts: Vec<String>,
    webview: tauri::Webview<R>,
    state: tauri::State<'_, AitoolsState>,
) -> std::result::Result<Vec<Vec<f32>>, String> {
    let plugin_id = plugin_id_from_label(webview.label())?;
    let broker_snapshot = state
        .model_broker
        .read()
        .map_err(|_| "model broker lock poisoned".to_string())?
        .clone();
    let keys = KeychainApiKeyProvider;
    let outcome = broker_snapshot
        .embed_texts(&state.http_client, &keys, plugin_id, &texts)
        .await
        .map_err(|e| e.to_string())?;
    Ok(outcome.vectors)
}

#[tauri::command]
fn telemetry_log<R: Runtime>(
    level: String,
    msg: String,
    fields: Map<String, Value>,
    webview: tauri::Webview<R>,
    request: tauri::ipc::Request<'_>,
    state: tauri::State<'_, AitoolsState>,
) -> std::result::Result<(), String> {
    let label = webview.label().to_string();
    let plugin_id = label.strip_prefix("plugin-").map(str::to_string);
    let trace_id = request
        .headers()
        .get("x-aitools-trace-id")
        .and_then(|v| v.to_str().ok())
        .map(str::to_string);
    if let Some(ref telemetry) = state.telemetry {
        telemetry.ingest_external(&level, &label, plugin_id, trace_id, &msg, fields);
    }
    Ok(())
}

fn to_http_response(reply: ProtocolReply) -> Response<Vec<u8>> {
    Response::builder()
        .status(reply.status)
        .header(CONTENT_TYPE, reply.content_type)
        .body(reply.body)
        .unwrap_or_else(|_| Response::new(Vec::new()))
}

/// Constructs the `aitools` Tauri v2 plugin with `aitools-plugin://`, `aitools-sync://`, and IPC commands.
pub fn init<R: Runtime>() -> TauriPlugin<R> {
    PluginBuilder::new("aitools")
        .setup(|app, _api| {
            if let Some(state) = app.try_state::<AitoolsState>() {
                state.attach_app_handle(app.clone());
            }
            Ok(())
        })
        .register_asynchronous_uri_scheme_protocol("aitools-plugin", |ctx, request, responder| {
            let label = ctx.webview_label().to_string();
            let uri = request.uri().to_string();
            let mounts = ctx.app_handle().state::<AitoolsState>().mounts.clone();
            tauri::async_runtime::spawn_blocking(move || {
                let reply = handle_plugin_asset_request(&label, &uri, &mounts);
                responder.respond(to_http_response(reply));
            });
        })
        .register_asynchronous_uri_scheme_protocol("aitools-sync", sync_dialog_dispatch::handle)
        .invoke_handler(tauri::generate_handler![
            launcher_search::search_features,
            featured_home_items,
            launcher_home_sections,
            launcher_mutate_state,
            reveal_in_finder,
            zero_query_suggestions,
            launcher_ipc::launch_item,
            launcher_ipc::dismiss_list_session,
            plugin_catalog::indexed_plugin_catalog,
            plugin_catalog::set_indexed_plugin_enabled,
            main_push::query_main_push,
            main_push::select_main_push,
            launcher_paste::read_launcher_copied_files,
            launcher_paste::read_launcher_native_paste,
            search_list_mode,
            select_list_item,
            sync_ztools_dir,
            submit_agent_prompt,
            run_agent_dag,
            resolve_hitl_step,
            invoke_legacy_list_feature,
            dsh_recent_logs,
            dsh_ingest_frontend_log,
            dsh_set_fault_injection,
            dsh_preload_status,
            db_get,
            db_put,
            db_remove,
            db_all_docs,
            ai_chat,
            ai_embed,
            telemetry_log,
        ])
        .build()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plugin_window::parse_plugin_url;
    use crate::protocols::handle_sync_request;
    use aitools_ai::launcher::LauncherHit;
    use aitools_js_bridge::build_initialization_script_with_preload_props;
    use base64::Engine as _;
    use tempfile::TempDir;

    /// The label the host reads from `webview.label()` for the launcher window.
    const HOST_OWNER: &str = "main";

    fn host_tier2_card(run: &HitlRun, node_id: &str) -> aitools_ai::approval::HitlRegistration {
        run.register(
            node_id,
            aitools_core::RiskTier::Tier2DestructiveOrExternal,
            std::time::Duration::from_secs(30),
        )
    }

    #[test]
    fn spec_016_r6a_resolving_one_card_keeps_the_sibling_card_protecting_focus() {
        let dir = TempDir::new().expect("temp dir");
        let state = AitoolsState::open(dir.path().join("db"), None, &[]).expect("state");
        let (_slot, run, _guard) = begin_agent_run(&state, HOST_OWNER).expect("run");
        let first = host_tier2_card(&run, "first");
        let second = host_tier2_card(&run, "second");

        assert!(
            state.hitl_broker.resolve(
                HOST_OWNER,
                run.id(),
                "first",
                first.approval_id(),
                HitlResolution::ApproveOnce,
            ),
            "the first card must answer its own identities"
        );
        assert!(
            state.is_focus_hide_suppressed(),
            "settling one approval must not release the pending sibling"
        );
        drop(second);
        drop(run);
        assert!(
            !state.is_focus_hide_suppressed(),
            "the last card leaving must release the window"
        );
    }

    #[test]
    fn spec_016_r6b_second_run_is_refused_without_queueing_or_registering_a_card() {
        let dir = TempDir::new().expect("temp dir");
        let state = AitoolsState::open(dir.path().join("db"), None, &[]).expect("state");
        let (slot, run, _guard) = begin_agent_run(&state, HOST_OWNER).expect("first run");

        assert!(
            matches!(begin_agent_run(&state, HOST_OWNER), Err(err) if err == "agent_run_busy"),
            "a second live run must be refused instead of queued"
        );
        assert!(
            !state.hitl_broker.has_pending(),
            "a refused run must not register an approval"
        );

        let card = host_tier2_card(&run, "dup");
        drop(card);
        drop(run);
        drop(slot);
        assert!(
            begin_agent_run(&state, HOST_OWNER).is_ok(),
            "settling a run must free the single active-run slot"
        );
    }

    #[test]
    fn spec_016_r6b_focus_suppression_follows_the_broker_pending_set() {
        let dir = TempDir::new().expect("temp dir");
        let state = AitoolsState::open(dir.path().join("db"), None, &[]).expect("state");
        assert!(
            !state.is_focus_hide_suppressed(),
            "an idle host must still hide on focus loss"
        );

        let (_slot, run, _guard) = begin_agent_run(&state, HOST_OWNER).expect("run");
        assert!(
            !state.is_focus_hide_suppressed(),
            "a run with no card must not block auto-hide"
        );

        let card = host_tier2_card(&run, "dup");
        assert!(
            state.is_focus_hide_suppressed(),
            "a live approval must suppress focus-loss auto-hide"
        );

        state.set_focus_hide_suppressed(true);
        drop(card);
        assert!(
            state.is_focus_hide_suppressed(),
            "the manual drag guard keeps suppressing until it is cleared"
        );
        state.set_focus_hide_suppressed(false);
        assert!(
            !state.is_focus_hide_suppressed(),
            "releasing the last card must hand auto-hide back to the window"
        );
    }

    #[test]
    fn spec_016_r6b_a_card_only_answers_the_run_and_owner_that_raised_it() {
        let dir = TempDir::new().expect("temp dir");
        let state = AitoolsState::open(dir.path().join("db"), None, &[]).expect("state");
        let (_slot, run, _guard) = begin_agent_run(&state, HOST_OWNER).expect("run");
        // Keep the registration alive: dropping it closes the channel and prunes the card.
        let card = host_tier2_card(&run, "dup");
        let approval_id = card.approval_id().to_owned();

        let wrong = [
            ("plugin-evil", run.id(), "dup", "foreign webview label"),
            (HOST_OWNER, "another-run", "dup", "foreign run identity"),
            (HOST_OWNER, run.id(), "other-node", "foreign node identity"),
        ];
        for (owner, other_run, node_id, why) in wrong {
            assert!(
                !state.hitl_broker.resolve(
                    owner,
                    other_run,
                    node_id,
                    &approval_id,
                    HitlResolution::ApproveOnce,
                ),
                "{why} must not be able to answer the card"
            );
            assert!(
                state.hitl_broker.has_pending(),
                "a refused answer must leave the card answerable"
            );
        }

        assert!(
            state.hitl_broker.resolve(
                HOST_OWNER,
                run.id(),
                "dup",
                &approval_id,
                HitlResolution::ApproveOnce,
            ),
            "all four identities matching must settle the card"
        );
        assert!(
            !state.hitl_broker.resolve(
                HOST_OWNER,
                run.id(),
                "dup",
                &approval_id,
                HitlResolution::Deny,
            ),
            "an approval must be single-use"
        );
    }

    #[test]
    fn spec_016_r6b_each_run_carries_its_own_policy_history() {
        let dir = TempDir::new().expect("temp dir");
        let state = AitoolsState::open(dir.path().join("db"), None, &[]).expect("state");
        let (slot, run, first) = begin_agent_run(&state, HOST_OWNER).expect("first run");
        first.approve_for_session("mcp.shell.exec");
        assert!(
            matches!(
                first.evaluate(
                    "mcp.shell.exec",
                    aitools_core::RiskTier::Tier1StateMutating,
                    "session grant",
                    &json!({}),
                    false,
                ),
                aitools_ai::hitl::GateDecision::Allow
            ),
            "the granting run must honour its own session approval"
        );
        drop(run);
        drop(slot);

        let (_slot, _run, second) = begin_agent_run(&state, HOST_OWNER).expect("next run");
        assert!(
            !Arc::ptr_eq(&first, &second),
            "each run must build its own policy guard"
        );
        assert!(
            matches!(
                second.evaluate(
                    "mcp.shell.exec",
                    aitools_core::RiskTier::Tier1StateMutating,
                    "carried-over grant",
                    &json!({}),
                    false,
                ),
                aitools_ai::hitl::GateDecision::RequireSessionApproval { .. }
            ),
            "a session grant from an earlier run must not carry over"
        );
    }

    #[test]
    fn spec_016_r6b_slot_stays_busy_while_a_blocking_holder_lives() {
        let slots = Arc::new(AgentRunSlots::default());
        let outer = slots.try_acquire().expect("run slot");
        let inner = slots.hold();

        assert!(
            slots.try_acquire().is_none(),
            "an in-flight OS read keeps the run owned"
        );
        drop(outer);
        assert!(
            slots.try_acquire().is_none(),
            "the slot frees only when the last holder is gone"
        );
        drop(inner);
        assert!(
            slots.try_acquire().is_some(),
            "a settled run must release the slot"
        );
    }

    #[test]
    fn spec_016_r6b_prompt_frames_are_enveloped_with_the_run_id() {
        let frame = AgentStreamMessage {
            run_id: "run-1".into(),
            event: AgentStreamEvent::NodeCompleted {
                node_id: "copy".into(),
                output: json!({ "retained": true }),
            },
        };
        let wire = serde_json::to_value(&frame).expect("frame must be serializable");
        assert_eq!(wire["run_id"], "run-1", "every frame names its run");
        // `AgentStreamEvent` is externally tagged, matching the shape the launcher reducer reads.
        assert_eq!(wire["event"]["node_completed"]["node_id"], "copy");
    }

    #[test]
    fn spec_016_r6b_dispatcher_releases_every_holder_once_the_dag_settles() {
        let dir = TempDir::new().expect("temp dir");
        let root = dir.path().join("files");
        std::fs::create_dir(&root).expect("fixture directory");
        let state = AitoolsState::open(dir.path().join("db"), None, &[]).expect("state");

        let (result, _events) = run_host_dispatcher_dag(
            &state,
            "os.files.find",
            json!({ "root": root, "pattern": "nothing" }),
        );
        assert!(
            result.is_ok(),
            "the read-only fixture must settle: {result:?}"
        );
        assert!(
            !state.hitl_broker.has_pending(),
            "a Tier-0 DAG must leave no approval behind"
        );
        assert!(
            state.agent_run.try_acquire().is_some(),
            "the blocking OS read must release its holder before the slot frees"
        );
    }

    fn run_host_dispatcher_dag(
        state: &AitoolsState,
        tool_name: &str,
        arguments: Value,
    ) -> (aitools_ai::Result<HashMap<String, Value>>, Vec<DagEvent>) {
        let plan = DagPlan {
            trace_id: "host-executor-fixture".into(),
            nodes: vec![aitools_ai::planner::DagNode {
                id: "host-read".into(),
                tool_name: tool_name.into(),
                // Exercise the dispatcher even for names absent from the advertised registry.
                risk_tier: aitools_core::RiskTier::Tier0ReadOnly,
                arguments,
                depends_on: vec![],
            }],
        };
        let (_slot, run, guard) = begin_agent_run(state, HOST_OWNER).expect("fixture run slot");
        let executor = build_tool_executor(Arc::clone(&state.agent_run));
        let mut events = Vec::new();
        let result = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .expect("host fixture runtime")
            .block_on(execute_dag(
                &plan,
                guard,
                &run,
                |event| events.push(event),
                Arc::new(executor),
            ));
        (result, events)
    }

    fn assert_host_node_failed(events: &[DagEvent], error: &aitools_ai::AiError) {
        assert!(
            matches!(events, [
                DagEvent::NodeStarted { node_id, .. },
                DagEvent::NodeFailed { node_id: failed_id, reason },
            ] if node_id == "host-read" && failed_id == node_id && reason == &error.to_string()),
            "expected one NodeFailed and no NodeCompleted, got {events:?}"
        );
    }

    #[test]
    fn spec_016_r6a_host_registry_advertises_exact_supported_tools() {
        let dir = TempDir::new().unwrap();
        let state = AitoolsState::open(dir.path(), None, &[]).unwrap();
        let registry = state.tool_registry.read().unwrap();
        let tools = registry.select_for_prompt("all host capabilities", "");
        let names: Vec<_> = tools.iter().map(|tool| tool.name.as_str()).collect();
        assert_eq!(names, ["os.clipboard.read", "os.files.find"]);
        assert_eq!(registry.len(), 2, "no unwired tools may be advertised");
        assert!(tools
            .iter()
            .all(|tool| tool.risk_tier == aitools_core::RiskTier::Tier0ReadOnly));
    }

    #[test]
    fn spec_016_r6a_host_dispatcher_finds_temp_file_through_dag() {
        let dir = TempDir::new().unwrap();
        let root = dir.path().join("files");
        std::fs::create_dir(&root).unwrap();
        let expected = root.join("Report.txt");
        std::fs::write(&expected, "isolated fixture").unwrap();
        std::fs::write(root.join("other.txt"), "not a match").unwrap();
        std::fs::write(root.join(".Report-hidden.txt"), "hidden").unwrap();
        let state = AitoolsState::open(dir.path().join("db"), None, &[]).unwrap();

        let (result, events) = run_host_dispatcher_dag(
            &state,
            "os.files.find",
            json!({ "root": root, "query": "REPORT" }),
        );
        let outputs = result.expect("the real dispatcher must read the isolated directory");
        let expected_output = json!({ "root": root, "matches": [expected] });
        assert_eq!(outputs.len(), 1);
        assert_eq!(outputs["host-read"], expected_output);
        assert_eq!(
            events,
            [
                DagEvent::NodeStarted {
                    node_id: "host-read".into(),
                    tool_name: "os.files.find".into(),
                },
                DagEvent::NodeCompleted {
                    node_id: "host-read".into(),
                    output: expected_output,
                },
            ]
        );
    }

    #[test]
    fn spec_016_r6a_host_dispatcher_unwired_tools_fail_without_completion() {
        let dir = TempDir::new().unwrap();
        let state = AitoolsState::open(dir.path(), None, &[]).unwrap();
        for tool in [
            "os.clipboard.write",
            "os.apps.launch",
            "plugin.unwired",
            "os.unknown",
        ] {
            let (result, events) = run_host_dispatcher_dag(&state, tool, json!({}));
            let error = result.expect_err("unwired tools must never return placeholder success");
            assert!(
                matches!(&error, aitools_ai::AiError::Provider(reason)
                    if reason.starts_with("unsupported_tool:") && reason.contains(tool)),
                "unexpected error for {tool}: {error}"
            );
            assert_host_node_failed(&events, &error);
        }
    }

    #[test]
    fn spec_016_r6a_host_dispatcher_missing_directory_is_an_error() {
        let dir = TempDir::new().unwrap();
        let state = AitoolsState::open(dir.path().join("db"), None, &[]).unwrap();
        let (result, events) = run_host_dispatcher_dag(
            &state,
            "os.files.find",
            json!({ "root": dir.path().join("missing"), "query": "" }),
        );
        let error = result.expect_err("a failed directory read must not become an empty success");
        assert!(
            matches!(&error, aitools_ai::AiError::Provider(reason)
                if reason.contains("os.files.find") && !reason.starts_with("unsupported_")),
            "unexpected read error: {error}"
        );
        assert_host_node_failed(&events, &error);
    }

    // New fail-closed contract test: intentionally not run against the old shell dispatcher.
    #[test]
    fn spec_016_r6a_host_dispatcher_rejects_shell_without_creating_marker() {
        let dir = TempDir::new().unwrap();
        let marker = dir.path().join("shell-must-not-run.marker");
        let state = AitoolsState::open(dir.path().join("db"), None, &[]).unwrap();
        #[cfg(target_os = "windows")]
        let command = format!("type nul > \"{}\"", marker.display());
        #[cfg(not(target_os = "windows"))]
        let command = format!(": > '{}'", marker.to_string_lossy().replace('\'', "'\\''"));

        let (result, events) =
            run_host_dispatcher_dag(&state, "os.shell.run", json!({ "command": command }));
        assert!(
            !marker.exists(),
            "the host must never launch the shell command"
        );
        let error = result.expect_err("shell execution lacks a verified cancellation contract");
        assert!(
            matches!(&error, aitools_ai::AiError::Provider(reason)
                if reason.starts_with("unsupported_cancellation:") && reason.contains("os.shell.run")),
            "unexpected shell error: {error}"
        );
        assert_host_node_failed(&events, &error);
    }

    /// Registers a minimal v1 `plugin.json` plugin so permission-gated sync tests have a loaded
    /// caller (`SPEC-016-R4a` denies unknown plugin IDs).
    fn load_v1_test_plugin(state: &AitoolsState, root: &std::path::Path, id: &str) {
        let plugin_dir = root.join(id);
        std::fs::create_dir_all(&plugin_dir).unwrap();
        std::fs::write(
            plugin_dir.join("plugin.json"),
            format!(
                r#"{{"name":"{id}","version":"1.0.0","preload":"preload.js","features":[{{"code":"run","cmds":["run"]}}]}}"#
            ),
        )
        .unwrap();
        std::fs::write(plugin_dir.join("preload.js"), "").unwrap();
        let result = state.sessions.sync_plugins_directory(root);
        assert_eq!(result.indexed_plugins, 1, "test plugin {id} must load");
    }

    #[test]
    fn inv_sec_01_blocks_cross_plugin_and_path_traversal() {
        let dir = TempDir::new().unwrap();
        let plugin_dir = dir.path().join("demo");
        let outside_file = dir.path().join("secret.txt");
        std::fs::create_dir_all(&plugin_dir).unwrap();
        std::fs::write(plugin_dir.join("index.html"), "<h1>ok</h1>").unwrap();
        std::fs::write(&outside_file, "top-secret").unwrap();

        let mounts = PluginMountRegistry::new();
        mounts.register_root("demo", &plugin_dir).unwrap();

        let ok =
            handle_plugin_asset_request("plugin-demo", "aitools-plugin://demo/index.html", &mounts);
        assert_eq!(ok.status, 200);
        assert_eq!(ok.body, b"<h1>ok</h1>");

        let cross =
            handle_plugin_asset_request("plugin-evil", "aitools-plugin://demo/index.html", &mounts);
        assert_eq!(cross.status, 403);

        let traversal = handle_plugin_asset_request(
            "plugin-demo",
            "aitools-plugin://demo/../secret.txt",
            &mounts,
        );
        assert_eq!(traversal.status, 403);
    }

    #[test]
    fn spec_002_r4_aitools_sync_enforces_caller_and_returns_real_rev() {
        let dir = TempDir::new().unwrap();
        let storage = StorageEngine::open(dir.path()).unwrap();
        let faults = Mutex::new(FaultInjectionConfig::default());

        let forbidden = handle_sync_request(
            "main",
            "aitools-sync://demo/db/put",
            br#"{"_id":"k1","v":1}"#,
            &storage,
            &faults,
        );
        assert_eq!(forbidden.status, 403);

        let put = handle_sync_request(
            "plugin-demo",
            "aitools-sync://demo/db/put",
            br#"{"_id":"k1","v":1}"#,
            &storage,
            &faults,
        );
        assert_eq!(put.status, 200);
        let put_json: Value = serde_json::from_slice(&put.body).unwrap();
        assert_eq!(put_json["ok"], true);
        let rev = put_json["rev"].as_str().unwrap().to_string();

        let get = handle_sync_request(
            "plugin-demo",
            "aitools-sync://demo/db/get",
            br#"{"id":"k1"}"#,
            &storage,
            &faults,
        );
        assert_eq!(get.status, 200);
        let get_json: Value = serde_json::from_slice(&get.body).unwrap();
        assert_eq!(get_json["_rev"], rev);

        // Fault injection triggers simulated LMDB conflict.
        faults.lock().unwrap().inject_lmdb_rev_conflict = true;
        let injected = handle_sync_request(
            "plugin-demo",
            "aitools-sync://demo/db/put",
            br#"{"_id":"k1","v":2}"#,
            &storage,
            &faults,
        );
        let inj_json: Value = serde_json::from_slice(&injected.body).unwrap();
        assert_eq!(inj_json["error"], true);
        assert_eq!(inj_json["name"], "conflict");
    }

    #[test]
    fn parse_plugin_url_rejects_invalid_plugin_ids() {
        let valid = parse_plugin_url("demo-1.0_a", "/index.html").unwrap();
        assert_eq!(valid.as_str(), "aitools-plugin://demo-1.0_a/index.html");

        assert!(matches!(
            parse_plugin_url("", "index.html"),
            Err(PluginError::InvalidPluginUrl { .. })
        ));
        assert!(matches!(
            parse_plugin_url("evil/path", "index.html"),
            Err(PluginError::InvalidPluginUrl { .. })
        ));
        assert!(matches!(
            parse_plugin_url("evil@host", "index.html"),
            Err(PluginError::InvalidPluginUrl { .. })
        ));
    }

    #[test]
    fn aitools_state_open_initializes_with_temp_dir() {
        let dir = TempDir::new().unwrap();
        let state = AitoolsState::open(dir.path(), None, &[]).unwrap();
        assert!(state.telemetry.is_none());
    }

    #[test]
    fn spec_012_r2_sdk_commands_enforce_plugin_isolation_and_persist_docs() {
        let dir = TempDir::new().unwrap();
        let storage = StorageEngine::open(dir.path()).unwrap();

        // Non-plugin caller webview labels are rejected.
        assert!(sdk_db_get(&storage, "main", "k1").is_err());

        let doc = Document {
            id: "clip-1".to_string(),
            rev: None,
            data: serde_json::json!({"text": "hello sdk"}),
        };
        let put = sdk_db_put(&storage, "plugin-smart-clip", doc).unwrap();
        assert_eq!(put.ok, Some(true));
        let rev = put.rev.expect("real rev must be returned");

        // Another plugin cannot read plugin-smart-clip's document.
        assert!(sdk_db_get(&storage, "plugin-other", "clip-1")
            .unwrap()
            .is_none());

        let fetched = sdk_db_get(&storage, "plugin-smart-clip", "clip-1")
            .unwrap()
            .expect("doc should exist for owner plugin");
        assert_eq!(fetched.rev.as_deref(), Some(rev.as_str()));
        assert_eq!(fetched.data["text"], "hello sdk");

        let all =
            sdk_db_all_docs(&storage, "plugin-smart-clip", Some("clip-".to_string())).unwrap();
        assert_eq!(all.len(), 1);

        let removed = sdk_db_remove(
            &storage,
            "plugin-smart-clip",
            "clip-1".to_string(),
            Some(rev),
        )
        .unwrap();
        assert_eq!(removed.ok, Some(true));
        assert!(sdk_db_get(&storage, "plugin-smart-clip", "clip-1")
            .unwrap()
            .is_none());
    }

    #[test]
    fn spec_015_r4_webview_shim_sync_call_and_preload_proxy() {
        let dir = TempDir::new().unwrap();
        let plugin_dir = dir.path().join("shim-demo");
        std::fs::create_dir_all(&plugin_dir).unwrap();
        std::fs::write(
            plugin_dir.join("plugin.json"),
            r#"{"name":"Shim Demo","version":"1.0.0","preload":"preload.js","features":[{"code":"run","cmds":["run"]}]}"#,
        )
        .unwrap();
        std::fs::write(
            plugin_dir.join("preload.js"),
            r#"window.demoApi = { greet: (name) => "hi:" + name };"#,
        )
        .unwrap();

        let state = AitoolsState::open(dir.path().join("db"), None, &[]).unwrap();
        let sync_res = state.sessions.sync_plugins_directory(dir.path());
        assert_eq!(sync_res.indexed_plugins, 1);

        let (_rt, info) = state
            .sessions
            .get_or_load_preload_session("plugin-ab4e")
            .or_else(|_| {
                let plugin_id = state.sessions.preload_status_summary().plugins[0]
                    .plugin_id
                    .clone();
                state.sessions.get_or_load_preload_session(&plugin_id)
            })
            .unwrap();
        let plugin_id = state.sessions.preload_status_summary().plugins[0]
            .plugin_id
            .clone();

        let script =
            build_initialization_script_with_preload_props(&plugin_id, &info.exported_props);
        assert!(
            script.contains("'ztools'")
                && script.contains("'utools'")
                && script.contains("'rubick'")
        );
        assert!(script.contains("__aitools_sync_call__"));
        assert!(script.contains("demoApi"));

        let label = format!("plugin-{plugin_id}");
        let uri = format!("aitools-sync://{plugin_id}/preload/invoke");
        let reply = handle_sync_request_with_session(
            &label,
            &uri,
            br#"{"propPath":"demoApi.greet","args":["world"]}"#,
            &state.sessions,
        );
        assert_eq!(reply.status, 200);
        let parsed: Value = serde_json::from_slice(&reply.body).unwrap();
        assert_eq!(parsed, Value::String("hi:world".to_string()));
    }

    #[test]
    fn spec_015_r5_sync_protocol_db_all_ops_attachments_and_promises() {
        let dir = TempDir::new().unwrap();
        let state = AitoolsState::open(dir.path(), None, &[]).unwrap();
        load_v1_test_plugin(&state, dir.path(), "p1");

        // Bulk insert mixed flat ZTools & envelope documents.
        let bulk = handle_sync_request_with_session(
            "plugin-p1",
            "aitools-sync://p1/db/bulkDocs",
            br#"{"docs":[{"_id":"k1","note":"flat-note"},{"_id":"k2","data":{"nested":42}}]}"#,
            &state.sessions,
        );
        assert_eq!(bulk.status, 200);
        let bulk_json: Value = serde_json::from_slice(&bulk.body).unwrap();
        assert_eq!(bulk_json.as_array().unwrap().len(), 2);

        let all_by_keys = handle_sync_request_with_session(
            "plugin-p1",
            "aitools-sync://p1/db/allDocs",
            br#"{"keys":["k2","missing"]}"#,
            &state.sessions,
        );
        assert_eq!(all_by_keys.status, 200);
        let docs: Value = serde_json::from_slice(&all_by_keys.body).unwrap();
        assert_eq!(docs.as_array().unwrap().len(), 1);
        assert_eq!(docs[0]["_id"], "k2");

        // Attachments put/get/type/remove roundtrip.
        let b64 = base64::engine::general_purpose::STANDARD.encode(b"png-bytes-test");
        let put_att = handle_sync_request_with_session(
            "plugin-p1",
            "aitools-sync://p1/db/putAttachment",
            format!(r#"{{"id":"img-1","data":"{b64}","type":"image/png"}}"#).as_bytes(),
            &state.sessions,
        );
        assert_eq!(put_att.status, 200);

        let get_att = handle_sync_request_with_session(
            "plugin-p1",
            "aitools-sync://p1/db/getAttachment",
            br#"{"id":"img-1"}"#,
            &state.sessions,
        );
        assert_eq!(get_att.status, 200);
        let att_val: Value = serde_json::from_slice(&get_att.body).unwrap();
        assert_eq!(att_val["data"], b64);
        assert_eq!(att_val["contentType"], "image/png");

        let att_type = handle_sync_request_with_session(
            "plugin-p1",
            "aitools-sync://p1/db/getAttachmentType",
            br#"{"id":"img-1"}"#,
            &state.sessions,
        );
        assert_eq!(
            serde_json::from_slice::<Value>(&att_type.body).unwrap(),
            Value::String("image/png".to_string())
        );

        let rm_att = handle_sync_request_with_session(
            "plugin-p1",
            "aitools-sync://p1/db/removeAttachment",
            br#"{"id":"img-1"}"#,
            &state.sessions,
        );
        assert_eq!(
            serde_json::from_slice::<Value>(&rm_att.body).unwrap()["ok"],
            json!(true)
        );
    }

    #[test]
    fn spec_015_r6_ztools_lifecycle_os_clipboard_shell_window_and_ai_apis() {
        let dir = TempDir::new().unwrap();
        let state = AitoolsState::open(dir.path(), None, &[]).unwrap();
        load_v1_test_plugin(&state, dir.path(), "z1");
        let mem_clip = Arc::new(aitools_native::context::MemoryClipboard::with_text("init"));
        state.sessions.set_clipboard_provider(mem_clip);
        let noop_ctl = Arc::new(NoopWindowController::default());
        state.sessions.set_window_controller(noop_ctl.clone());

        let cp = handle_sync_request_with_session(
            "plugin-z1",
            "aitools-sync://z1/clipboard/copyText",
            br#"{"text":"copied-value"}"#,
            &state.sessions,
        );
        assert_eq!(cp.status, 200);
        let read = handle_sync_request_with_session(
            "plugin-z1",
            "aitools-sync://z1/clipboard/readText",
            b"{}",
            &state.sessions,
        );
        assert_eq!(
            serde_json::from_slice::<Value>(&read.body).unwrap(),
            Value::String("copied-value".to_string())
        );

        let notif = handle_sync_request_with_session(
            "plugin-z1",
            "aitools-sync://z1/notification/show",
            br#"{"body":"Hello ZTools"}"#,
            &state.sessions,
        );
        assert_eq!(notif.status, 200);
        assert_eq!(noop_ctl.notifications.lock().unwrap().len(), 1);

        let open_ext = handle_sync_request_with_session(
            "plugin-z1",
            "aitools-sync://z1/shell/openExternal",
            br#"{"url":"https://example.com"}"#,
            &state.sessions,
        );
        assert_eq!(open_ext.status, 200);
        assert_eq!(
            noop_ctl.shell_actions.lock().unwrap()[0].1,
            "https://example.com"
        );

        let ai_models = handle_sync_request_with_session(
            "plugin-z1",
            "aitools-sync://z1/ai/allModels",
            b"{}",
            &state.sessions,
        );
        assert_eq!(ai_models.status, 200);
        let models: Value = serde_json::from_slice(&ai_models.body).unwrap();
        assert!(models.as_array().unwrap().len() >= 3);

        let ai_resp = handle_sync_request_with_session(
            "plugin-z1",
            "aitools-sync://z1/ai/chat",
            br#"{"prompt":"ping","model":"fast"}"#,
            &state.sessions,
        );
        assert_eq!(ai_resp.status, 200);
        let chat_json: Value = serde_json::from_slice(&ai_resp.body).unwrap();
        assert_eq!(chat_json["backend"], "offline_mock");
    }

    #[test]
    fn spec_016_r2_launch_item_and_list_mode_dispatch_all_five_kinds() {
        let dir = TempDir::new().unwrap();
        let workspace_builtin = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("plugins")
            .join("builtin");

        let ztools_list_dir = dir.path().join("list-demo");
        std::fs::create_dir_all(&ztools_list_dir).unwrap();
        std::fs::write(
            ztools_list_dir.join("plugin.json"),
            r#"{"name":"List Demo","version":"1.0.0","preload":"preload.js","features":[{"code":"items","cmds":["items"]}]}"#,
        )
        .unwrap();
        std::fs::write(
            ztools_list_dir.join("preload.js"),
            r#"window.exports = {
                items: {
                    mode: "list",
                    args: {
                        enter: (action, callbackSetList) => {
                            callbackSetList([{ title: "Alpha", description: "first" }, { title: "Beta", description: "second" }]);
                        },
                        search: (action, word, callbackSetList) => {
                            const list = [{ title: "Alpha", description: "first" }, { title: "Beta", description: "second" }];
                            callbackSetList(list.filter(i => i.title.toLowerCase().includes(word.toLowerCase())));
                        },
                        select: (action, item, callbackSetList) => {
                            window.utools.outPlugin(false);
                            return "selected:" + item.title;
                        }
                    }
                }
            };"#,
        )
        .unwrap();

        let state = AitoolsState::open(dir.path().join("db"), None, &[]).unwrap();
        state
            .sessions
            .set_execution_mode(aitools_js_bridge::PreloadExecutionMode::PureRustOnly);
        let noop_ctl = Arc::new(NoopWindowController::default());
        state.sessions.set_window_controller(noop_ctl.clone());

        let builtin_sync = state.sessions.sync_plugins_directory(&workspace_builtin);
        assert_eq!(builtin_sync.indexed_plugins, 8);
        let custom_sync = state.sessions.sync_plugins_directory(dir.path());
        assert_eq!(custom_sync.indexed_plugins, 1);

        // 1. WebView plugin launch -> OpenedWindow
        let launched_ui = state
            .sessions
            .launch_item(
                "clipboard-history",
                "clipboard-history",
                "",
                None,
                None,
                None,
            )
            .unwrap();
        assert!(matches!(launched_ui, LaunchResult::OpenedWindow { .. }));

        // 2. Wasm plugin launch -> WasmResult (with manifest permission rejection check too!)
        let launched_wasm = state
            .sessions
            .launch_item("format_json", "json-codec", r#"{"ok":1}"#, None, None, None)
            .unwrap();
        match launched_wasm {
            LaunchResult::WasmResult { output, .. } => {
                assert_eq!(output["result"]["valid"], json!(true));
            }
            other => panic!("expected WasmResult, got {other:?}"),
        }

        // Manifest permission isolation on v2 plugin: `json-codec` has NO `db.write` or `network`.
        let denied = handle_sync_request_with_session(
            "plugin-json-codec",
            "aitools-sync://json-codec/db/put",
            br#"{"_id":"x","v":1}"#,
            &state.sessions,
        );
        assert_eq!(denied.status, 403);

        // 3. ZTools headless list mode (QuickJsNodeCompat PureRustOnly) -> ListMode -> search -> select
        let list_plugin_id = state
            .sessions
            .preload_status_summary()
            .plugins
            .into_iter()
            .find(|p| p.plugin_id.starts_with("list-demo"))
            .unwrap()
            .plugin_id;
        let launched_list = state
            .sessions
            .launch_item("items", &list_plugin_id, "", Some("list"), None, None)
            .unwrap();
        let session_id = match launched_list {
            LaunchResult::ListMode {
                session_id, items, ..
            } => {
                assert_eq!(items.len(), 2);
                session_id
            }
            other => panic!("expected ListMode, got {other:?}"),
        };
        let filtered = state
            .sessions
            .search_list_mode(&session_id, &list_plugin_id, "items", "beta", None)
            .unwrap();
        assert_eq!(filtered.items.len(), 1);
        assert_eq!(filtered.items[0].title, "Beta");
        let selected = state
            .sessions
            .select_list_item(
                &session_id,
                &list_plugin_id,
                "items",
                json!({ "title": "Beta" }),
                0,
            )
            .unwrap();
        assert!(selected.ok);
        assert_eq!(selected.out_plugin, Some(true));

        // 4. Macro launch -> MacroStarted
        let mac = state
            .sessions
            .launch_item(
                "macro:daily",
                "builtin",
                "",
                Some("macro"),
                Some("tr-1"),
                None,
            )
            .unwrap();
        assert!(matches!(mac, LaunchResult::MacroStarted { .. }));

        // 5. DSH preload summary + PureRustOnly gap enforcement
        let gap_dir = TempDir::new().unwrap();
        let gap_plugin = gap_dir.path().join("gap-demo");
        std::fs::create_dir_all(&gap_plugin).unwrap();
        std::fs::write(
            gap_plugin.join("plugin.json"),
            r#"{"name":"Gap Demo","version":"1.0.0","preload":"preload.js","features":[{"code":"gap","cmds":["gap"]}]}"#,
        )
        .unwrap();
        std::fs::write(
            gap_plugin.join("preload.js"),
            r#"const { Worker } = require('worker_threads'); window.gap = Worker;"#,
        )
        .unwrap();
        let gap_sync = state.sessions.sync_plugins_directory(gap_dir.path());
        assert_eq!(gap_sync.indexed_plugins, 1);
        let gap_err = state
            .sessions
            .get_or_load_preload_session("gap-demo")
            .unwrap_err();
        assert!(gap_err.message.contains("gap"));

        let dsh_summary = state.sessions.preload_status_summary();
        assert_eq!(dsh_summary.execution_mode, "PureRustOnly");
        assert!(dsh_summary.node_compat_gap_count >= 1);
        assert!(dsh_summary
            .plugins
            .iter()
            .any(|p| p.plugin_id == list_plugin_id && p.active_tier == "QuickJsNodeCompat"));
    }

    #[test]
    fn inv_sec_01_app_icon_protocol_enforces_host_allowlist_and_caches_png() {
        let dir = TempDir::new().unwrap();
        let cache_dir = dir.path().join("icon-cache");
        let plugin_dir = dir.path().join("demo");
        std::fs::create_dir_all(&plugin_dir).unwrap();
        std::fs::write(plugin_dir.join("index.html"), "<h1>demo</h1>").unwrap();

        let src_png = dir.path().join("sample.png");
        let img = aitools_native::app_catalog::render_app_icon_png_128;
        let _ = img;
        std::fs::write(
            &src_png,
            base64::engine::general_purpose::STANDARD
                .decode("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=")
                .unwrap(),
        )
        .unwrap();

        let mounts = PluginMountRegistry::new();
        mounts.set_icon_cache_dir(&cache_dir);
        mounts.register_root("demo", &plugin_dir).unwrap();
        let icon_uri = mounts.register_icon(&src_png).expect("icon uri");
        assert!(icon_uri.starts_with("aitools-plugin://__app_icon__/"));
        assert!(icon_uri.ends_with(".png"));

        // Host main & dsh can read registered 16-hex.png icons.
        let main_ok = handle_plugin_asset_request("main", &icon_uri, &mounts);
        assert_eq!(main_ok.status, 200);
        assert_eq!(main_ok.content_type, "image/png");
        assert!(main_ok.body.starts_with(b"\x89PNG\r\n\x1a\n"));

        let dsh_ok = handle_plugin_asset_request("dsh", &icon_uri, &mounts);
        assert_eq!(dsh_ok.status, 200);
        assert_eq!(dsh_ok.body, main_ok.body);

        let icon_id = icon_uri
            .strip_prefix("aitools-plugin://__app_icon__/")
            .unwrap()
            .strip_suffix(".png")
            .unwrap();
        assert!(cache_dir.join(format!("{icon_id}.png")).is_file());

        // Sandboxed plugin-* webviews MUST get 403 for __app_icon__!
        let plugin_blocked = handle_plugin_asset_request("plugin-demo", &icon_uri, &mounts);
        assert_eq!(plugin_blocked.status, 403);

        // main/dsh MUST get 403 for non-__app_icon__ hosts, unregistered hex IDs, or invalid paths.
        assert_eq!(
            handle_plugin_asset_request("main", "aitools-plugin://demo/index.html", &mounts).status,
            403
        );
        assert_eq!(
            handle_plugin_asset_request(
                "main",
                "aitools-plugin://__app_icon__/0000000000000000.png",
                &mounts
            )
            .status,
            403
        );
        assert_eq!(
            handle_plugin_asset_request(
                "main",
                "aitools-plugin://__app_icon__/../secret.png",
                &mounts
            )
            .status,
            403
        );
        assert_eq!(
            handle_plugin_asset_request(
                "main",
                "aitools-plugin://__app_icon__/nothex.png",
                &mounts
            )
            .status,
            403
        );
        // Existing plugin isolation stays intact.
        assert_eq!(
            handle_plugin_asset_request("plugin-demo", "aitools-plugin://demo/index.html", &mounts)
                .status,
            200
        );
        assert_eq!(
            handle_plugin_asset_request("plugin-evil", "aitools-plugin://demo/index.html", &mounts)
                .status,
            403
        );
    }

    #[test]
    fn spec_016_r1_featured_home_items_combines_plugins_and_apps_with_icon_uris() {
        let dir = TempDir::new().unwrap();
        let state = AitoolsState::open(dir.path().join("lmdb"), None, &[]).unwrap();

        let workspace_builtin = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("plugins")
            .join("builtin");
        let _ = state.sessions.sync_plugins_directory(&workspace_builtin);

        // Add a local ZTools-style plugin with a PNG logo file.
        let z_dir = dir.path().join("ztools");
        let z_plugin = z_dir.join("z-sample");
        std::fs::create_dir_all(&z_plugin).unwrap();
        std::fs::write(
            z_plugin.join("plugin.json"),
            r#"{"name":"ZSample","title":"ZSample Tool","version":"1.0.0","logo":"logo.png","main":"index.html","features":[{"code":"z-open","explain":"Sample tool","cmds":["zsample"]}]}"#,
        )
        .unwrap();
        std::fs::write(z_plugin.join("index.html"), "<h1>z</h1>").unwrap();
        std::fs::write(
            z_plugin.join("logo.png"),
            base64::engine::general_purpose::STANDARD
                .decode("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=")
                .unwrap(),
        )
        .unwrap();
        let _ = state.sessions.sync_plugins_directory(&z_dir);

        // Register a mock app with icon_path.
        let app_icon = dir.path().join("Safari.png");
        std::fs::copy(z_plugin.join("logo.png"), &app_icon).unwrap();
        state
            .sessions
            .register_apps(vec![aitools_native::app_catalog::LauncherApp {
                name: "Safari".to_string(),
                path: "/System/Cryptexes/App/System/Applications/Safari.app".to_string(),
                aliases: vec!["com.apple.Safari".to_string()],
                bundle_id: Some("com.apple.Safari".to_string()),
                icon_path: Some(app_icon.to_string_lossy().into_owned()),
            }])
            .unwrap();

        let items = state.sessions.featured_home_items(27);
        assert!(items.len() >= 10);
        assert!(items.iter().any(|h| h.plugin_id == "clipboard-history"));
        let z_hit = items.iter().find(|h| h.plugin_id == "zsample").unwrap();
        assert!(z_hit
            .icon
            .as_deref()
            .is_some_and(|u| u.starts_with("aitools-plugin://__app_icon__/")));
        let safari_hit = items
            .iter()
            .find(|h| h.feature_code == "app:Safari")
            .unwrap();
        assert_eq!(safari_hit.kind.as_deref(), Some("app"));
        assert!(safari_hit
            .icon
            .as_deref()
            .is_some_and(|u| u.starts_with("aitools-plugin://__app_icon__/")));

        let capped = state.sessions.featured_home_items(3);
        assert_eq!(capped.len(), 3);

        // Host-only check: featured-home-items MUST be in default.toml and NOT in guest-sandbox.toml.
        let default_toml = include_str!("../permissions/default.toml");
        let guest_toml = include_str!("../permissions/guest-sandbox.toml");
        assert!(default_toml.contains("allow-featured-home-items"));
        assert!(!guest_toml.contains("featured-home-items"));
    }

    fn crc32(data: &[u8]) -> u32 {
        let mut crc: u32 = 0xffff_ffff;
        for &b in data {
            crc ^= u32::from(b);
            for _ in 0..8 {
                let mask = (crc & 1).wrapping_neg();
                crc = (crc >> 1) ^ (0xedb8_8320 & mask);
            }
        }
        !crc
    }

    fn adler32(data: &[u8]) -> u32 {
        let mut s1: u32 = 1;
        let mut s2: u32 = 0;
        for &b in data {
            s1 = (s1 + u32::from(b)) % 65521;
            s2 = (s2 + s1) % 65521;
        }
        (s2 << 16) | s1
    }

    fn push_png_chunk(out: &mut Vec<u8>, tag: &[u8; 4], payload: &[u8]) {
        out.extend_from_slice(&(payload.len() as u32).to_be_bytes());
        out.extend_from_slice(tag);
        out.extend_from_slice(payload);
        let mut crc_input = Vec::with_capacity(4 + payload.len());
        crc_input.extend_from_slice(tag);
        crc_input.extend_from_slice(payload);
        out.extend_from_slice(&crc32(&crc_input).to_be_bytes());
    }

    fn build_test_rgba_png(
        width: u32,
        height: u32,
        mut pixel_fn: impl FnMut(u32, u32) -> [u8; 4],
    ) -> Vec<u8> {
        let mut raw = Vec::with_capacity((height * (1 + width * 4)) as usize);
        for y in 0..height {
            raw.push(0); // filter type 0
            for x in 0..width {
                raw.extend_from_slice(&pixel_fn(x, y));
            }
        }
        assert!(raw.len() <= 65535);
        let len = raw.len() as u16;
        let nlen = !len;
        let mut zlib = Vec::with_capacity(raw.len() + 11);
        zlib.extend_from_slice(&[0x78, 0x01, 0x01]);
        zlib.extend_from_slice(&len.to_le_bytes());
        zlib.extend_from_slice(&nlen.to_le_bytes());
        zlib.extend_from_slice(&raw);
        zlib.extend_from_slice(&adler32(&raw).to_be_bytes());

        let mut png = Vec::new();
        png.extend_from_slice(b"\x89PNG\r\n\x1a\n");
        let mut ihdr = Vec::with_capacity(13);
        ihdr.extend_from_slice(&width.to_be_bytes());
        ihdr.extend_from_slice(&height.to_be_bytes());
        ihdr.extend_from_slice(&[8, 6, 0, 0, 0]); // 8-bit RGBA
        push_png_chunk(&mut png, b"IHDR", &ihdr);
        push_png_chunk(&mut png, b"IDAT", &zlib);
        push_png_chunk(&mut png, b"IEND", &[]);
        png
    }

    fn silhouette_png_bytes(fg: [u8; 4]) -> Vec<u8> {
        build_test_rgba_png(32, 32, |x, y| {
            if (8..24).contains(&x) && (8..24).contains(&y) {
                fg
            } else {
                [0, 0, 0, 0]
            }
        })
    }

    #[test]
    fn spec_016_r2_host_launcher_lmdb_persistence_and_curated_seed_survive_reopen() {
        let dir = TempDir::new().unwrap();
        let db_dir = dir.path().join("lmdb");
        let workspace_builtin = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("plugins")
            .join("builtin");

        let app_icon = dir.path().join("app_mono.png");
        std::fs::write(&app_icon, silhouette_png_bytes([10, 12, 14, 255])).unwrap();
        let apps = vec![
            aitools_native::app_catalog::LauncherApp {
                name: "Safari".to_string(),
                path: "/System/Cryptexes/App/System/Applications/Safari.app".to_string(),
                aliases: vec!["com.apple.Safari".to_string()],
                bundle_id: Some("com.apple.Safari".to_string()),
                icon_path: Some(app_icon.to_string_lossy().into_owned()),
            },
            aitools_native::app_catalog::LauncherApp {
                name: "Terminal".to_string(),
                path: "/System/Applications/Utilities/Terminal.app".to_string(),
                aliases: vec![],
                bundle_id: Some("com.apple.Terminal".to_string()),
                icon_path: None,
            },
        ];

        {
            let state = AitoolsState::open(&db_dir, None, &[]).unwrap();
            let _ = state.sessions.sync_plugins_directory(&workspace_builtin);
            state.sessions.register_apps(apps.clone()).unwrap();

            let home = state.sessions.launcher_home_sections(Some(27)).unwrap();
            assert_eq!(
                home.pinned.len(),
                9,
                "expected ~9 curated initial pinned items"
            );
            assert!(home.pinned.iter().all(|h| h.is_pinned == Some(true)));
            assert!(home.pinned.iter().all(|h| h.target_path.is_some()));

            // system-apps icons MUST keep icon_is_dark = None even when source PNG is monochrome!
            let safari = home
                .featured
                .iter()
                .find(|h| h.feature_code == "app:Safari")
                .unwrap();
            assert_eq!(safari.icon_is_dark, None);

            // Reorder pinned items (swap first two) and verify persistence across reopen.
            let mut reordered: Vec<LauncherItemRef> = home
                .pinned
                .iter()
                .map(|h| LauncherItemRef {
                    plugin_id: h.plugin_id.clone(),
                    feature_code: h.feature_code.clone(),
                })
                .collect();
            reordered.swap(0, 1);
            let after_reorder = state
                .sessions
                .launcher_mutate_state(LauncherStateMutation::ReorderPinned {
                    items: reordered.clone(),
                })
                .unwrap();
            assert_eq!(
                after_reorder.pinned[0].feature_code,
                reordered[0].feature_code
            );

            // Unpin every item down to [] and verify it stays [] after reopen (not re-seeded!).
            for r in &reordered {
                let _ = state
                    .sessions
                    .launcher_mutate_state(LauncherStateMutation::Unpin {
                        plugin_id: r.plugin_id.clone(),
                        feature_code: r.feature_code.clone(),
                    })
                    .unwrap();
            }
            let empty_pinned = state.sessions.launcher_home_sections(None).unwrap();
            assert!(empty_pinned.pinned.is_empty());

            // Launch json-codec + timestamp-calc, then remove json-codec from recent.
            let _ = state
                .sessions
                .launch_item("format_json", "json-codec", r#"{"a":1}"#, None, None, None)
                .unwrap();
            let _ = state
                .sessions
                .launch_item("convert_timestamp", "timestamp-calc", "", None, None, None)
                .unwrap();
            let after_launches = state.sessions.launcher_home_sections(None).unwrap();
            assert_eq!(after_launches.recent.len(), 2);
            assert_eq!(after_launches.recent[0].plugin_id, "timestamp-calc");
            assert_eq!(after_launches.recent[1].plugin_id, "json-codec");
            assert_eq!(after_launches.recent[1].use_count, Some(1));

            let after_remove = state
                .sessions
                .launcher_mutate_state(LauncherStateMutation::RemoveRecent {
                    plugin_id: "json-codec".to_string(),
                    feature_code: "format_json".to_string(),
                })
                .unwrap();
            assert_eq!(after_remove.recent.len(), 1);
            assert_eq!(after_remove.recent[0].plugin_id, "timestamp-calc");
        }

        // Reopen LMDB at same path: pinned stays [], removed recent stays excluded, usage persists!
        {
            let reopened = AitoolsState::open(&db_dir, None, &[]).unwrap();
            let _ = reopened.sessions.sync_plugins_directory(&workspace_builtin);
            reopened.sessions.register_apps(apps).unwrap();

            let home = reopened.sessions.launcher_home_sections(None).unwrap();
            assert!(
                home.pinned.is_empty(),
                "unpinned empty state must survive reopen without re-seeding"
            );
            assert_eq!(home.recent.len(), 1);
            assert_eq!(home.recent[0].plugin_id, "timestamp-calc");
            assert_eq!(home.recent[0].use_count, Some(1));

            // Relaunching json-codec clears removed flag and increments use_count -> 2.
            let _ = reopened
                .sessions
                .launch_item("format_json", "json-codec", "{}", None, None, None)
                .unwrap();
            let refreshed = reopened.sessions.launcher_home_sections(None).unwrap();
            assert_eq!(refreshed.recent.len(), 2);
            assert_eq!(refreshed.recent[0].plugin_id, "json-codec");
            assert_eq!(refreshed.recent[0].use_count, Some(2));

            // Pin one item and verify recent history cap of 36.
            let pinned_resp = reopened
                .sessions
                .launcher_mutate_state(LauncherStateMutation::Pin {
                    plugin_id: "json-codec".to_string(),
                    feature_code: "format_json".to_string(),
                })
                .unwrap();
            assert_eq!(pinned_resp.pinned.len(), 1);
            for i in 0..40 {
                let code = format!("macro:m-{i}");
                let _ = reopened
                    .sessions
                    .launch_item(&code, "builtin", "", Some("macro"), None, None)
                    .unwrap();
            }
            let capped_recent = reopened.sessions.launcher_home_sections(None).unwrap();
            assert_eq!(capped_recent.recent.len(), 36);
            assert_eq!(capped_recent.recent[0].feature_code, "macro:m-39");
        }
    }

    #[test]
    fn spec_016_r2_icon_adaptation_list_mode_and_search_ranking() {
        let dir = TempDir::new().unwrap();
        let plugins_dir = dir.path().join("plugins");

        // 1. Dark monochrome file-path icon (list mode preload plugin)
        let dark_dir = plugins_dir.join("dark-list");
        std::fs::create_dir_all(&dark_dir).unwrap();
        std::fs::write(
            dark_dir.join("logo.png"),
            silhouette_png_bytes([15, 18, 22, 255]),
        )
        .unwrap();
        std::fs::write(
            dark_dir.join("plugin.json"),
            r#"{"name":"dark-list","title":"Dark List","version":"1.0.0","logo":"logo.png","preload":"preload.js","features":[{"code":"dl","cmds":["samecmd"]}]}"#,
        )
        .unwrap();
        std::fs::write(
            dark_dir.join("preload.js"),
            r#"window.exports = { dl: { mode: "list", args: { enter: (_a, cb) => cb([{ title: "Row 1" }]) } } };"#,
        )
        .unwrap();

        // 2. Light monochrome data:image/png;base64,... icon
        let light_dir = plugins_dir.join("light-data");
        std::fs::create_dir_all(&light_dir).unwrap();
        let light_b64 = base64::engine::general_purpose::STANDARD
            .encode(silhouette_png_bytes([245, 248, 252, 255]));
        std::fs::write(
            light_dir.join("plugin.json"),
            format!(
                r#"{{"name":"light-data","title":"Light Data","version":"1.0.0","logo":"data:image/png;base64,{light_b64}","preload":"preload.js","features":[{{"code":"ld","cmds":["samecmd"]}}]}}"#
            ),
        )
        .unwrap();
        std::fs::write(
            light_dir.join("preload.js"),
            r#"window.exports = { ld: { mode: "none", args: { enter: () => "ok" } } };"#,
        )
        .unwrap();

        // 3. Multi-color gradient icon + three `over` plugins for recommendation ranking
        let grad_png = build_test_rgba_png(32, 32, |x, y| {
            if (8..24).contains(&x) && (8..24).contains(&y) {
                [((x - 8) * 16) as u8, 40, ((y - 8) * 16) as u8, 255]
            } else {
                [0, 0, 0, 0]
            }
        });
        for (name, extra_logo) in [
            ("over-alpha", true),
            ("over-beta", false),
            ("over-gamma", false),
        ] {
            let pdir = plugins_dir.join(name);
            std::fs::create_dir_all(&pdir).unwrap();
            if extra_logo {
                std::fs::write(pdir.join("logo.png"), &grad_png).unwrap();
            }
            let logo_field = if extra_logo {
                r#""logo":"logo.png","#
            } else {
                ""
            };
            std::fs::write(
                pdir.join("plugin.json"),
                format!(
                    r#"{{"name":"{name}","version":"1.0.0",{logo_field}"preload":"preload.js","features":[{{"code":"act","cmds":[{{"type":"over","label":"Run {name}"}}]}}]}}"#
                ),
            )
            .unwrap();
            std::fs::write(
                pdir.join("preload.js"),
                r#"window.exports = { act: { mode: "none", args: { enter: () => "done" } } };"#,
            )
            .unwrap();
        }

        let state = AitoolsState::open(dir.path().join("lmdb"), None, &[]).unwrap();
        let sync_res = state.sessions.sync_plugins_directory(&plugins_dir);
        assert_eq!(sync_res.indexed_plugins, 5);

        // Launch light-data twice so it wins `use_count` tie-break over dark-list for "samecmd".
        let _ = state
            .sessions
            .launch_item("ld", "light-data", "samecmd", None, None, None)
            .unwrap();
        let _ = state
            .sessions
            .launch_item("ld", "light-data", "samecmd", None, None, None)
            .unwrap();

        // Launch dark-list once -> ListMode must include plugin_icon + plugin_icon_is_dark: Some(true).
        let list_res = state
            .sessions
            .launch_item("dl", "dark-list", "samecmd", Some("list"), None, None)
            .unwrap();
        match list_res {
            LaunchResult::ListMode {
                plugin_icon,
                plugin_icon_is_dark,
                ..
            } => {
                assert!(plugin_icon.is_some());
                assert_eq!(plugin_icon_is_dark, Some(true));
            }
            other => panic!("expected ListMode, got {other:?}"),
        }

        // Verify search_features enrichment + use_count tie-break
        let search_same = {
            let idx = state.search_index.read().unwrap();
            let LauncherDecision::DeterministicResults { mut matches, .. } =
                evaluate_launcher_input(&idx, "samecmd", false, false).unwrap()
            else {
                panic!("expected hits");
            };
            state.sessions.enrich_and_rank_search_hits(&mut matches);
            matches
        };
        assert_eq!(search_same[0].plugin_id, "light-data");
        assert_eq!(search_same[0].use_count, Some(2));
        assert_eq!(search_same[0].icon_is_dark, Some(false));
        assert_eq!(search_same[1].plugin_id, "dark-list");
        assert_eq!(search_same[1].use_count, Some(1));
        assert_eq!(search_same[1].icon_is_dark, Some(true));

        // Verify gradient icon has icon_is_dark == None and over-gamma usage + recommendation pinning.
        // Ensure over-alpha starts unpinned in `pinned_items` so isolation from `recommendation_pinned` is explicit.
        let before_rec_pinned: Vec<(String, String)> = state
            .sessions
            .launcher_mutate_state(LauncherStateMutation::Unpin {
                plugin_id: "over-alpha".to_string(),
                feature_code: "act".to_string(),
            })
            .unwrap()
            .pinned
            .into_iter()
            .map(|h| (h.plugin_id, h.feature_code))
            .collect();
        for _ in 0..3 {
            let _ = state
                .sessions
                .launch_item("act", "over-gamma", "arbitrary query", None, None, None)
                .unwrap();
        }
        let after_pin_alpha: Vec<(String, String)> = state
            .sessions
            .launcher_mutate_state(LauncherStateMutation::PinRecommendation {
                plugin_id: "over-alpha".to_string(),
                feature_code: "act".to_string(),
            })
            .unwrap()
            .pinned
            .into_iter()
            .map(|h| (h.plugin_id, h.feature_code))
            .collect();
        assert_eq!(
            after_pin_alpha, before_rec_pinned,
            "PinRecommendation must never mutate pinned_items"
        );
        let _ = state
            .sessions
            .launcher_mutate_state(LauncherStateMutation::PinRecommendation {
                plugin_id: "over-beta".to_string(),
                feature_code: "act".to_string(),
            })
            .unwrap();
        let _ = state
            .sessions
            .launcher_mutate_state(LauncherStateMutation::MoveRecommendationToFront {
                plugin_id: "over-beta".to_string(),
                feature_code: "act".to_string(),
            })
            .unwrap();

        let over_hits = {
            let idx = state.search_index.read().unwrap();
            let LauncherDecision::DeterministicResults { mut matches, .. } =
                evaluate_launcher_input(&idx, "arbitrary query", false, false).unwrap()
            else {
                panic!("expected over hits");
            };
            state.sessions.enrich_and_rank_search_hits(&mut matches);
            matches
        };
        let over_order: Vec<&str> = over_hits
            .iter()
            .filter(|h| h.match_type == "over")
            .map(|h| h.plugin_id.as_str())
            .collect();
        assert_eq!(over_order, vec!["over-beta", "over-alpha", "over-gamma"]);
        let alpha_hit = over_hits
            .iter()
            .find(|h| h.plugin_id == "over-alpha")
            .unwrap();
        assert_eq!(alpha_hit.icon_is_dark, None, "gradient icon stays None");
        assert_eq!(alpha_hit.is_recommendation_pinned, Some(true));
        assert_eq!(
            alpha_hit.is_pinned, None,
            "recommendation pin is isolated from pinned_items"
        );

        // Unpin over-beta -> falls back behind over-alpha (pinned) and over-gamma (use_count=3)
        let _ = state
            .sessions
            .launcher_mutate_state(LauncherStateMutation::UnpinRecommendation {
                plugin_id: "over-beta".to_string(),
                feature_code: "act".to_string(),
            })
            .unwrap();
        let after_unpin_hits = {
            let idx = state.search_index.read().unwrap();
            let LauncherDecision::DeterministicResults { mut matches, .. } =
                evaluate_launcher_input(&idx, "arbitrary query", false, false).unwrap()
            else {
                panic!("expected over hits");
            };
            state.sessions.enrich_and_rank_search_hits(&mut matches);
            matches
        };
        let over_order_after: Vec<&str> = after_unpin_hits
            .iter()
            .filter(|h| h.match_type == "over")
            .map(|h| h.plugin_id.as_str())
            .collect();
        assert_eq!(
            over_order_after,
            vec!["over-alpha", "over-gamma", "over-beta"]
        );

        // Wire serde tag verification for LauncherStateMutation
        let parsed_mut: LauncherStateMutation = serde_json::from_str(
            r#"{"op":"reorder_pinned","items":[{"plugin_id":"a","feature_code":"b"}]}"#,
        )
        .unwrap();
        assert!(matches!(
            parsed_mut,
            LauncherStateMutation::ReorderPinned { .. }
        ));
    }

    #[test]
    fn spec_016_r4_new_host_launcher_commands_enforce_guest_403_and_safe_reveal() {
        let dir = TempDir::new().unwrap();
        let state = AitoolsState::open(dir.path(), None, &[]).unwrap();

        assert!(ensure_host_webview("main").is_ok());
        assert!(ensure_host_webview("dsh").is_ok());
        assert!(ensure_host_webview("plugin-guest")
            .unwrap_err()
            .contains("403"));

        // reveal_in_finder must never accept arbitrary raw filesystem paths outside catalog/plugins.
        assert!(!state
            .sessions
            .reveal_in_finder("system-apps", "/etc/passwd")
            .unwrap());
        assert!(!state
            .sessions
            .reveal_in_finder("unknown-plugin", "missing-feature")
            .unwrap());

        let default_toml = include_str!("../permissions/default.toml");
        let guest_toml = include_str!("../permissions/guest-sandbox.toml");
        for cmd in [
            "launcher-home-sections",
            "launcher-mutate-state",
            "reveal-in-finder",
        ] {
            assert!(default_toml.contains(&format!("allow-{cmd}")));
            assert!(!guest_toml.contains(cmd));
        }
    }

    #[test]
    fn spec_016_r2_over_pin_beats_higher_over_score_and_direct_matches_stay_first() {
        let dir = TempDir::new().unwrap();
        let state = AitoolsState::open(dir.path(), None, &[]).unwrap();

        state
            .sessions
            .launcher_mutate_state(LauncherStateMutation::PinRecommendation {
                plugin_id: "over-pinned-low".to_string(),
                feature_code: "act".to_string(),
            })
            .unwrap();

        let mut hits = vec![
            LauncherHit::new("act", "over-unpinned-high", "Unpinned High", 75, "over"),
            LauncherHit::new("act", "over-pinned-low", "Pinned Low", 45, "over"),
            LauncherHit::new("calc", "builtin-calc", "Calculator", 90, "exact"),
        ];

        state.sessions.enrich_and_rank_search_hits(&mut hits);
        let order: Vec<&str> = hits.iter().map(|h| h.plugin_id.as_str()).collect();
        assert_eq!(
            order,
            vec!["builtin-calc", "over-pinned-low", "over-unpinned-high"]
        );
    }

    #[test]
    fn spec_016_r2_launcher_mutations_trim_whitespace_and_reject_empty_refs() {
        let dir = TempDir::new().unwrap();
        let state = AitoolsState::open(dir.path(), None, &[]).unwrap();

        let bad_cases = [
            LauncherStateMutation::Pin {
                plugin_id: "   ".to_string(),
                feature_code: "ok".to_string(),
            },
            LauncherStateMutation::Unpin {
                plugin_id: "ok".to_string(),
                feature_code: "\t".to_string(),
            },
            LauncherStateMutation::ReorderPinned {
                items: vec![
                    LauncherItemRef::new("valid-plugin", "valid-code"),
                    LauncherItemRef::new("", "missing-plugin"),
                ],
            },
            LauncherStateMutation::RemoveRecent {
                plugin_id: "ok".to_string(),
                feature_code: " ".to_string(),
            },
            LauncherStateMutation::PinRecommendation {
                plugin_id: " ".to_string(),
                feature_code: "ok".to_string(),
            },
        ];
        for mutation in bad_cases {
            let err = state
                .sessions
                .launcher_mutate_state(mutation)
                .expect_err("whitespace-only identifier must fail validation");
            assert!(
                matches!(err, PluginError::InvalidInput(_)),
                "expected PluginError::InvalidInput, got {err:?}"
            );
        }

        // Padded Pin + unpadded Unpin normalize consistently to the same item key.
        let after_pin = state
            .sessions
            .launcher_mutate_state(LauncherStateMutation::Pin {
                plugin_id: " builtin ".to_string(),
                feature_code: " macro:hello ".to_string(),
            })
            .unwrap();
        assert!(after_pin
            .pinned
            .iter()
            .any(|h| h.plugin_id == "builtin" && h.feature_code == "macro:hello"));

        let after_unpin = state
            .sessions
            .launcher_mutate_state(LauncherStateMutation::Unpin {
                plugin_id: "builtin".to_string(),
                feature_code: "macro:hello".to_string(),
            })
            .unwrap();
        assert!(!after_unpin
            .pinned
            .iter()
            .any(|h| h.plugin_id == "builtin" && h.feature_code == "macro:hello"));
    }
}
