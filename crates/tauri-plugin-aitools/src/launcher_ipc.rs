//! Tauri entry point for potentially blocking launcher actions.

use std::sync::Arc;

use aitools_core::matcher::FixedTextRuleRef;
use aitools_js_bridge::{ListPushEvent, ListPushSink};
use tauri::{ipc::Channel, Runtime, State, Webview};

use crate::{
    ensure_host_webview, plugin_launch::LaunchRequest, AitoolsState, ChannelListSink, LaunchResult,
};

/// Launches a host search result and routes attached text through rule validation.
///
/// # Errors
/// Rejects non-host callers, invalid launch arguments, and failed dispatches.
#[tauri::command]
#[expect(
    clippy::too_many_arguments,
    reason = "Tauri IPC command parameters map directly to flat JSON invoke keys"
)]
pub(crate) async fn launch_item<R: Runtime>(
    feature_code: String,
    plugin_id: String,
    query: String,
    kind: Option<String>,
    trace_id: Option<String>,
    file_paths: Option<Vec<String>>,
    image_data_url: Option<String>,
    text_selected: Option<bool>,
    text_rule: Option<FixedTextRuleRef>,
    cmd_type: Option<String>,
    on_list_event: Channel<ListPushEvent>,
    webview: Webview<R>,
    state: State<'_, AitoolsState>,
) -> Result<LaunchResult, String> {
    ensure_host_webview(webview.label())?;
    let text_selected = text_selected.unwrap_or_default();
    if text_rule.is_some() && !text_selected {
        return Err("A text rule requires an attached text selection".into());
    }
    let sessions = Arc::clone(&state.sessions);
    let sink: Arc<dyn ListPushSink> = Arc::new(ChannelListSink {
        channel: on_list_event,
    });
    // A synchronous plugin invoke holds Tauri's plugin-store lock. Building a
    // WebView reenters the plugin hooks and needs that same lock. Preload and
    // Wasm execution also must not block the UI or async executor.
    tauri::async_runtime::spawn_blocking(move || {
        let request = LaunchRequest {
            feature_code: &feature_code,
            plugin_id: &plugin_id,
            query: &query,
            kind: kind.as_deref(),
            trace_id: trace_id.as_deref(),
            file_paths: file_paths.as_deref(),
            image_data_url: image_data_url.as_deref(),
            cmd_type: cmd_type.as_deref(),
        };
        let result = if text_selected {
            sessions.launch_pasted_text(request, text_rule, Some(sink))
        } else {
            sessions.launch(request, Some(sink))
        };
        result.map_err(|err| err.to_string())
    })
    .await
    .map_err(|err| format!("launcher task failed: {err}"))?
}

#[tauri::command]
pub(crate) fn dismiss_list_session<R: Runtime>(
    plugin_id: String,
    feature_code: String,
    session_id: String,
    trace_id: String,
    webview: Webview<R>,
    state: State<'_, AitoolsState>,
) -> Result<bool, String> {
    ensure_main_list_owner(webview.label())?;
    let _span =
        tracing::info_span!("dismiss_list_session", trace_id = %trace_id, plugin_id = %plugin_id)
            .entered();
    state
        .sessions
        .dismiss_list_session(&plugin_id, &feature_code, &session_id)
        .map_err(|error| error.to_string())
}

fn ensure_main_list_owner(label: &str) -> Result<(), String> {
    if label != "main" {
        return Err("only the main launcher may dismiss a list session".to_owned());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spec_015_r7b_dismissal_ipc_is_main_only() {
        assert!(ensure_main_list_owner("main").is_ok());
        for label in ["dsh", "plugin-mixed", "aux", ""] {
            assert!(ensure_main_list_owner(label).is_err());
        }
        assert!(
            include_str!("../permissions/default.toml").contains("\"allow-dismiss-list-session\"")
        );
        assert!(!include_str!("../permissions/guest-sandbox.toml")
            .contains("\"allow-dismiss-list-session\""));
    }
}
