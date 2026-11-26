//! Keep a legacy guest's synchronous XHR contract without blocking the UI thread.

use std::sync::{
    atomic::{AtomicBool, AtomicU64, Ordering},
    Arc,
};

use aitools_core::storage::validate_sync_caller;
use serde_json::json;
use tauri::{http::Request, Manager, Runtime, UriSchemeContext, UriSchemeResponder};

use crate::{
    protocols::{handle_sync_request_with_session, parse_scheme_authority_and_path, ProtocolReply},
    to_http_response, AitoolsState,
};

static PICKER_IN_FLIGHT: AtomicBool = AtomicBool::new(false);
static DIALOG_SEQUENCE: AtomicU64 = AtomicU64::new(0);

pub(crate) fn handle<R: Runtime>(
    ctx: UriSchemeContext<'_, R>,
    request: Request<Vec<u8>>,
    responder: UriSchemeResponder,
) {
    let label = ctx.webview_label();
    let uri = request.uri().to_string();
    let state = ctx.app_handle().state::<AitoolsState>();
    if let Some(plugin_id) = blocking_dialog_caller(label, &uri) {
        let Some(slot) = DialogSlot::try_claim(&PICKER_IN_FLIGHT) else {
            responder.respond(to_http_response(ProtocolReply::json(
                409,
                &json!({
                    "error": true, "message": "Another plugin file dialog is open"
                }),
            )));
            return;
        };
        let sessions = Arc::clone(&state.sessions);
        let label = label.to_owned();
        let body = request.into_body();
        let app = ctx.app_handle().clone();
        // Tauri's blocking picker itself schedules UI work on the event loop.
        // Return from the WebKit scheme callback before waiting for that work.
        tauri::async_runtime::spawn_blocking(move || {
            let id = DIALOG_SEQUENCE.fetch_add(1, Ordering::Relaxed);
            let trace_id = format!("legacy-picker-{id}");
            let _span = tracing::info_span!("legacy_picker", %trace_id, %plugin_id).entered();
            let reply = handle_sync_request_with_session(&label, &uri, &body, &sessions);
            drop(slot);
            let response = to_http_response(reply);
            let _ = app.run_on_main_thread(move || responder.respond(response));
        });
    } else {
        let reply = handle_sync_request_with_session(label, &uri, request.body(), &state.sessions);
        responder.respond(to_http_response(reply));
    }
}

fn blocking_dialog_caller(label: &str, uri: &str) -> Option<String> {
    // Avoid another URI parse/allocation for the common storage and preload RPCs.
    if !uri.contains("/dialog/") {
        return None;
    }
    let (plugin, op) = parse_scheme_authority_and_path(uri, "aitools-sync")?;
    (matches!(
        op.as_str(),
        "dialog/showOpenDialog" | "dialog/showSaveDialog"
    ) && validate_sync_caller(label, &plugin).is_ok())
    .then_some(plugin)
}

struct DialogSlot<'a>(&'a AtomicBool);

impl<'a> DialogSlot<'a> {
    fn try_claim(flag: &'a AtomicBool) -> Option<Self> {
        flag.compare_exchange(false, true, Ordering::Acquire, Ordering::Relaxed)
            .ok()?;
        Some(Self(flag))
    }
}

impl Drop for DialogSlot<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spec_015_r6a_dialog_dispatch_requires_the_exact_operation_and_caller() {
        for op in ["showOpenDialog", "showSaveDialog"] {
            let uri = format!("aitools-sync://fixture/dialog/{op}?x=1");
            assert_eq!(
                blocking_dialog_caller("plugin-fixture", &uri).as_deref(),
                Some("fixture")
            );
            assert_eq!(blocking_dialog_caller("plugin-other", &uri), None);
            assert_eq!(blocking_dialog_caller("main", &uri), None);
        }
        assert_eq!(
            blocking_dialog_caller(
                "plugin-fixture",
                "aitools-sync://fixture/db/get?x=/dialog/showOpenDialog"
            ),
            None
        );
        assert_eq!(
            blocking_dialog_caller(
                "plugin-fixture",
                "aitools-sync://fixture/dialog/showOpenDialog/more"
            ),
            None
        );
    }

    #[test]
    fn spec_015_r6a_guest_dialog_wait_is_off_main_and_contention_is_bounded() {
        let source = include_str!("sync_dialog_dispatch.rs");
        let worker = source
            .split("tauri::async_runtime::spawn_blocking(move || {")
            .nth(1)
            .unwrap();
        let wait = worker.find("handle_sync_request_with_session(").unwrap();
        let respond = worker.find("app.run_on_main_thread(").unwrap();
        let inline_fallback = worker.find("} else {").unwrap();
        assert!(wait < respond && respond < inline_fallback);

        let flag = AtomicBool::new(false);
        let initial = DialogSlot::try_claim(&flag).unwrap();
        assert!(DialogSlot::try_claim(&flag).is_none());
        drop(initial);
        assert!(DialogSlot::try_claim(&flag).is_some());
    }
}
