//! Launcher action routing for local apps, WebView, QuickJS and Wasm features.

use std::{path::Path, sync::Arc};

use aitools_core::{Cmd, LoadedPlugin, PluginRuntimeTier};
use aitools_js_bridge::{ListPushSink, PreloadLoadInfo};
use aitools_native::app_catalog::launch_application;
use serde_json::{json, Value};
use tracing::info_span;

use crate::{
    session::{LaunchResult, PluginSessionManager, PluginWindowSpec},
    session_ops::execute_wasm_plugin,
    PluginError,
};

pub(crate) struct LaunchRequest<'a> {
    pub feature_code: &'a str,
    pub plugin_id: &'a str,
    pub query: &'a str,
    pub kind: Option<&'a str>,
    pub trace_id: Option<&'a str>,
    pub file_paths: Option<&'a [String]>,
    pub image_data_url: Option<&'a str>,
    /// Matched `mainPush` cmd type (`SPEC-015-R8`); replaces the inferred action `type`.
    pub cmd_type: Option<&'a str>,
}

impl PluginSessionManager {
    /// Launches a desktop app, WebView plugin, headless feature, Wasm module or macro.
    ///
    /// # Errors
    ///
    /// Returns [`PluginError`] if the target cannot be resolved or launched.
    pub fn launch_item(
        &self,
        feature_code: &str,
        plugin_id: &str,
        query: &str,
        kind: Option<&str>,
        trace_id: Option<&str>,
        list_sink: Option<Arc<dyn ListPushSink>>,
    ) -> crate::Result<LaunchResult> {
        self.launch(
            LaunchRequest {
                feature_code,
                plugin_id,
                query,
                kind,
                trace_id,
                file_paths: None,
                image_data_url: None,
                cmd_type: None,
            },
            list_sink,
        )
    }

    /// Enter the trusted OCR diagnostic with the same image validation as the launcher.
    ///
    /// # Errors
    /// Returns the ordinary launch error for invalid images, plugin state or feature rules.
    #[cfg(feature = "hidden-window-fixture")]
    #[doc(hidden)]
    pub fn launch_ocr_image_fixture(
        &self,
        data_url: &str,
        trace_id: &str,
    ) -> crate::Result<LaunchResult> {
        self.launch(
            LaunchRequest {
                feature_code: "ocr",
                plugin_id: "ocr-new",
                query: "",
                kind: None,
                trace_id: Some(trace_id),
                file_paths: None,
                image_data_url: Some(data_url),
                cmd_type: None,
            },
            None,
        )
    }

    /// Enter the trusted OCR diagnostic through the launcher's file rules.
    ///
    /// # Errors
    /// Returns the ordinary launch error if the file or OCR command does not match.
    #[cfg(feature = "hidden-window-fixture")]
    #[doc(hidden)]
    pub fn launch_ocr_file_fixture(
        &self,
        path: String,
        trace_id: &str,
    ) -> crate::Result<LaunchResult> {
        self.launch(
            LaunchRequest {
                feature_code: "ocr",
                plugin_id: "ocr-new",
                query: "",
                kind: None,
                trace_id: Some(trace_id),
                file_paths: Some(&[path]),
                image_data_url: None,
                cmd_type: None,
            },
            None,
        )
    }

    pub(crate) fn launch(
        &self,
        request: LaunchRequest<'_>,
        list_sink: Option<Arc<dyn ListPushSink>>,
    ) -> crate::Result<LaunchResult> {
        let LaunchRequest {
            feature_code,
            plugin_id,
            query,
            kind,
            trace_id,
            file_paths,
            image_data_url,
            cmd_type,
        } = request;
        if let Some(cmd_type) = cmd_type {
            if !matches!(cmd_type, "text" | "regex" | "over") {
                return Err(PluginError::InvalidInput(format!(
                    "unknown cmd type '{cmd_type}'"
                )));
            }
            if file_paths.is_some() || image_data_url.is_some() {
                return Err(PluginError::InvalidInput(
                    "a cmd type cannot accompany a media selection".into(),
                ));
            }
        }
        let trace = trace_id.unwrap_or("launch-0");
        let _span = info_span!(
            "launch_item",
            plugin_id = %plugin_id,
            feature_code = %feature_code,
            trace_id = %trace
        )
        .entered();

        let _permit = if plugin_id == "system-apps" {
            None
        } else {
            Some(self.plugin_enablement.enter(plugin_id)?)
        };
        if plugin_id != "system-apps"
            && self.loaded_plugin(plugin_id).is_some()
            && !self.source_current(plugin_id)
        {
            return Err(PluginError::NotFound(format!(
                "plugin '{plugin_id}' source is unavailable"
            )));
        }
        let media_action = match (file_paths, image_data_url) {
            (Some(_), Some(_)) => {
                return Err(PluginError::InvalidInput(
                    "Only one media selection is allowed".into(),
                ))
            }
            (Some(paths), None) => Some(self.file_launch_action(plugin_id, feature_code, paths)?),
            (None, Some(data_url)) => {
                Some(self.image_launch_action(plugin_id, feature_code, data_url)?)
            }
            (None, None) => None,
        };

        // 1. OS Application Launch
        if media_action.is_none()
            && (plugin_id == "system-apps"
                || kind == Some("app")
                || feature_code.starts_with("app:"))
        {
            let app = self
                .app_catalog
                .read()
                .map_err(|_| PluginError::LockPoisoned("app_catalog"))?
                .get(feature_code)
                .cloned();
            let app_name = app.as_ref().map_or_else(
                || feature_code.trim_start_matches("app:").to_string(),
                |a| a.name.clone(),
            );
            let target = app.as_ref().map_or_else(
                || app_name.clone(),
                |a| {
                    if Path::new(&a.path).exists() {
                        a.path.clone()
                    } else {
                        a.bundle_id.clone().unwrap_or_else(|| a.path.clone())
                    }
                },
            );
            launch_application(&target)?;
            let _ = self.window_controller().hide_main_window();
            let effective_plugin = if plugin_id.trim().is_empty() {
                "system-apps"
            } else {
                plugin_id
            };
            self.record_successful_launch(effective_plugin, feature_code);
            return Ok(LaunchResult::LaunchedApp {
                app_name,
                hide_main: Some(true),
            });
        }

        // 2. Workflow Macro Launch
        if media_action.is_none() && (kind == Some("macro") || feature_code.starts_with("macro:")) {
            self.record_successful_launch(plugin_id, feature_code);
            return Ok(LaunchResult::MacroStarted {
                macro_id: feature_code.trim_start_matches("macro:").to_string(),
                trace_id: trace.to_string(),
            });
        }

        let plugin = self.loaded_plugin(plugin_id).ok_or_else(|| {
            PluginError::NotFound(format!("plugin '{plugin_id}' is not installed or indexed"))
        })?;

        if !self.source_current(plugin_id) {
            return Err(PluginError::NotFound(format!(
                "plugin '{plugin_id}' source is unavailable"
            )));
        }

        // 3. Tier-3 Sandboxed Wasm Execution
        if plugin.tier == PluginRuntimeTier::RustWasm
            || (plugin.wasm_entry.is_some() && plugin.main.is_none())
        {
            if media_action.is_some() {
                return Err(PluginError::InvalidInput(
                    "Wasm plugins do not accept launcher media selections".into(),
                ));
            }
            let inject_fuel = self
                .faults
                .lock()
                .is_ok_and(|f| f.inject_wasm_fuel_exhaustion);
            if inject_fuel {
                return Err(PluginError::Execution(
                    "DSH fault injected: Wasmtime out of fuel".to_string(),
                ));
            }
            let wasm_rel = plugin.wasm_entry.as_deref().ok_or_else(|| {
                PluginError::NotFound(format!("wasm plugin '{plugin_id}' missing wasm_entry"))
            })?;
            let wasm_path = plugin.root_dir.join(wasm_rel);
            let host = self.wasm_host.get_or_start()?;
            let output = execute_wasm_plugin(&host, plugin_id, feature_code, query, &wasm_path)?;
            self.record_successful_launch(&plugin.id, feature_code);
            return Ok(LaunchResult::WasmResult {
                plugin_id: plugin.id,
                feature_code: feature_code.to_string(),
                output,
            });
        }

        let action =
            media_action.unwrap_or_else(|| enter_action(&plugin, feature_code, query, cmd_type));
        let preload = plugin
            .preload
            .as_ref()
            .map(|_| {
                self.get_or_load_preload_session(&plugin.id)
                    .map_err(|err| PluginError::Execution(err.message))
            })
            .transpose()?;

        if let Some((runtime, info)) = &preload {
            let mode = export_mode(info, feature_code, kind);
            if mode == Some("list") || mode == Some("none") || plugin.main.is_none() {
                return self.enter_headless(
                    &plugin,
                    runtime,
                    action,
                    mode == Some("list"),
                    list_sink,
                );
            }
            runtime.enter(feature_code, &action).map_err(|err| {
                PluginError::Execution(format!("preload onPluginEnter failed: {err}"))
            })?;
        }

        if let Some(entry_path) = &plugin.main {
            let exported_props = preload
                .as_ref()
                .map_or(&[][..], |(_, info)| info.exported_props.as_slice());
            self.release_main_push_page(&plugin.id);
            let window_label = self
                .window_controller()
                .open_plugin_window(PluginWindowSpec {
                    plugin_id: &plugin.id,
                    entry_path,
                    title: &plugin.name,
                    width: f64::from(plugin.window_width),
                    height: f64::from(plugin.window_height),
                    exported_props,
                    init_action: Some(action),
                })?;
            let _ = self.window_controller().hide_main_window();
            self.record_successful_launch(&plugin.id, feature_code);
            return Ok(LaunchResult::OpenedWindow {
                plugin_id: plugin.id,
                window_label,
                hide_main: Some(true),
            });
        }

        Err(PluginError::InvalidInput(format!(
            "plugin '{}' has neither HTML main, Wasm entry, nor preload entry",
            plugin.id
        )))
    }
}

/// Entry action; `type` is the matched cmd type when known (`SPEC-015-R8`), else inferred.
pub(crate) fn enter_action(
    plugin: &LoadedPlugin,
    feature_code: &str,
    query: &str,
    cmd_type: Option<&str>,
) -> Value {
    let cmd_type = cmd_type.unwrap_or_else(|| infer_action_type(plugin, feature_code, query));
    json!({
        "code": feature_code,
        "type": cmd_type,
        "payload": query,
        "from": "main",
    })
}

pub(crate) fn declared_feature<'a>(
    plugin: &'a LoadedPlugin,
    feature_code: &str,
) -> Option<&'a aitools_core::Feature> {
    let features = plugin
        .v1
        .as_ref()
        .map(|v| v.features.as_slice())
        .or_else(|| plugin.v2.as_ref().map(|v| v.features.as_slice()))?;
    features.iter().find(|feature| feature.code == feature_code)
}

fn infer_action_type(plugin: &LoadedPlugin, feature_code: &str, query: &str) -> &'static str {
    if let Some(feat) = declared_feature(plugin, feature_code) {
        let mut saw_over = false;
        let mut saw_regex = false;
        for cmd in &feat.cmds {
            match cmd {
                Cmd::Text(t) if t.eq_ignore_ascii_case(query.trim()) => return "text",
                Cmd::Typed(typed) => match typed.type_ {
                    aitools_core::CmdType::Over => saw_over = true,
                    aitools_core::CmdType::Regex => saw_regex = true,
                    aitools_core::CmdType::Files
                    | aitools_core::CmdType::Img
                    | aitools_core::CmdType::Window => {}
                },
                Cmd::Text(_) => {}
            }
        }
        if saw_regex {
            return "regex";
        }
        if saw_over {
            return "over";
        }
    }
    "text"
}

pub(crate) fn export_mode<'a>(
    info: &'a PreloadLoadInfo,
    feature_code: &str,
    kind: Option<&str>,
) -> Option<&'a str> {
    info.export_features
        .iter()
        .find(|feature| feature.code == feature_code)
        .map(|feature| feature.mode.as_str())
        .or_else(|| (kind == Some("list")).then_some("list"))
}
