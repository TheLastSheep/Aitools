//! Regressions for the fail-closed sync-op permission surface and the real window-type answer
//! (`SPEC-016-R4a`, `SPEC-015-R6e`).
use std::path::Path;

use serde_json::json;
use tempfile::TempDir;

use crate::protocols::handle_sync_request_with_session;
use crate::session::required_permissions_for_op;
use crate::session_ops::window_type_for_caller_label;
use crate::AitoolsState;

fn write_plugin(dir: &Path, dir_name: &str, manifest_name: &str, manifest: &str) -> String {
    let root = dir.join("plugins").join(dir_name);
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join(manifest_name), manifest).unwrap();
    std::fs::write(
        root.join("index.html"),
        "<!doctype html><title>fixture</title>",
    )
    .unwrap();
    let plugin = aitools_core::load_plugin_dir(&root).unwrap();
    plugin.id
}

const V1_MANIFEST: &str = r#"{"name":"legacy-fixture","version":"1.0.0","main":"index.html","features":[{"code":"run","cmds":["legacycmd"]}]}"#;

const V2_MANIFEST: &str = r#"{"id":"v2-fixture","name":"V2 Fixture","version":"1.0.0","runtime":"native-ui","main":"index.html","permissions":["db.read"],"features":[{"code":"run","cmds":["v2cmd"]}]}"#;

const V2_BARE_MANIFEST: &str = r#"{"id":"v2-bare","name":"V2 Bare","version":"1.0.0","runtime":"native-ui","main":"index.html","permissions":[],"features":[{"code":"run","cmds":["barecmd"]}]}"#;

fn state_with_plugins() -> (TempDir, AitoolsState, String, String, String) {
    let dir = TempDir::new().unwrap();
    let db = dir.path().join("db");
    let state = AitoolsState::open(&db, None, &[]).unwrap();
    let v1_root = dir.path().join("plugins").join("fixture-v1");
    let v2_root = dir.path().join("plugins").join("fixture-v2");
    let v2_bare_root = dir.path().join("plugins").join("fixture-v2-bare");
    let v1_id = write_plugin(dir.path(), "fixture-v1", "plugin.json", V1_MANIFEST);
    let v2_id = write_plugin(
        dir.path(),
        "fixture-v2",
        "aitools.manifest.json",
        V2_MANIFEST,
    );
    let v2_bare_id = write_plugin(
        dir.path(),
        "fixture-v2-bare",
        "aitools.manifest.json",
        V2_BARE_MANIFEST,
    );
    {
        let mut plugins = state.sessions.loaded_plugins.write().unwrap();
        plugins.insert(
            v1_id.clone(),
            aitools_core::load_plugin_dir(&v1_root).unwrap(),
        );
        plugins.insert(
            v2_id.clone(),
            aitools_core::load_plugin_dir(&v2_root).unwrap(),
        );
        plugins.insert(
            v2_bare_id.clone(),
            aitools_core::load_plugin_dir(&v2_bare_root).unwrap(),
        );
    }
    (dir, state, v1_id, v2_id, v2_bare_id)
}

#[test]
fn spec_016_r4a_unknown_sync_ops_are_denied_for_v1_and_v2() {
    let (_dir, state, v1_id, v2_id, v2_bare_id) = state_with_plugins();
    let sessions = &state.sessions;

    for op in [
        "system/teleport",
        "db/replicateStateFromCloud",
        "input/injectKey",
        "ubrowser/goto",
        "window/createBrowserWindow",
        "shell/trashItem",
        "",
    ] {
        assert!(
            required_permissions_for_op(op).is_none(),
            "{op} must not be part of the known surface"
        );
        let v1 = sessions.check_sync_permission(&v1_id, op).unwrap_err();
        assert_eq!(v1.status, 403, "v1 must be denied for {op}: {v1:?}");
        let v2 = sessions.check_sync_permission(&v2_id, op).unwrap_err();
        assert_eq!(v2.status, 403, "v2 must be denied for {op}: {v2:?}");
    }

    // v1 keeps compatibility on the known surface.
    assert!(sessions.check_sync_permission(&v1_id, "db/get").is_ok());
    assert!(sessions
        .check_sync_permission(&v1_id, "clipboard/readText")
        .is_ok());

    // v2 still needs the declared permission for a sensitive op, and passes with it.
    let denied = sessions
        .check_sync_permission(&v2_id, "clipboard/readText")
        .unwrap_err();
    assert_eq!(denied.status, 403, "{denied:?}");
    assert!(sessions.check_sync_permission(&v2_id, "db/get").is_ok());
    // The same op is denied for a v2 manifest that declares nothing.
    let bare = sessions
        .check_sync_permission(&v2_bare_id, "db/get")
        .unwrap_err();
    assert_eq!(bare.status, 403, "{bare:?}");
}

#[test]
fn spec_016_r4a_known_permission_free_ops_stay_compatible() {
    let (_dir, state, v1_id, _v2_id, v2_bare_id) = state_with_plugins();
    let sessions = &state.sessions;

    // A v2 manifest with no permissions at all must still reach every op that was permission-free
    // before the table existed; none of them may fall through to an "unknown op" denial.
    let permission_free = [
        "shell/beep",
        "window/setSubInput",
        "window/setSubInputValue",
        "window/removeSubInput",
        "window/subInputFocus",
        "window/subInputBlur",
        "window/subInputSelect",
        "window/redirect",
        "window/outPlugin",
        "window/hideMainWindow",
        "window/hideMainWindowTypeString",
        "window/showMainWindow",
        "window/setExpendHeight",
        "window/getWindowType",
        "window/findInPage",
        "window/stopFindInPage",
        "system/getPath",
        "system/getPathForFile",
        "system/getFileIcon",
        "system/getAppName",
        "system/getAppVersion",
        "system/getNativeId",
        "system/isDev",
        "system/isMacOs",
        "system/isWindows",
        "system/isLinux",
        "system/isDarkColors",
        "system/getThemeInfo",
        "system/screenCapture",
        "system/simulateKeyboardTap",
        "system/simulateMouseMove",
        "system/simulateMouseClick",
        "system/readCurrentBrowserUrl",
        "system/readCurrentFolderPath",
        "display/getPrimaryDisplay",
        "display/getAllDisplays",
        "display/getCursorScreenPoint",
        "display/getDisplayNearestPoint",
        "display/getDisplayMatching",
        "display/dipToScreenPoint",
        "display/screenToDipPoint",
        "display/dipToScreenRect",
        "display/screenToDipRect",
        "features/getFeatures",
        "features/setFeature",
        "features/removeFeature",
        "features/registerMainPush",
        "features/mainPushResult",
        "dialog/showOpenDialog",
        "dialog/showSaveDialog",
        "preload/invoke",
        "preload/props",
    ];
    for op in permission_free {
        assert_eq!(
            required_permissions_for_op(op),
            Some(&[][..]),
            "{op} must be known and permission-free"
        );
        assert!(
            sessions.check_sync_permission(&v2_bare_id, op).is_ok(),
            "v2 without permissions must keep {op}"
        );
        assert!(
            sessions.check_sync_permission(&v1_id, op).is_ok(),
            "v1 must keep {op}"
        );
    }

    // Sensitive ops still require a declaration for v2.
    for op in [
        "db/get",
        "db/put",
        "clipboard/readText",
        "clipboard/copyText",
        "notification/show",
        "shell/openExternal",
        "shell/openPath",
        "shell/showItemInFolder",
        "ai/chat",
        "ai/allModels",
        "ai/abort",
        "http/get",
    ] {
        assert!(
            required_permissions_for_op(op).is_some_and(|req| !req.is_empty()),
            "{op} must require a permission"
        );
        let denied = sessions.check_sync_permission(&v2_bare_id, op).unwrap_err();
        assert_eq!(denied.status, 403, "{op}: {denied:?}");
    }
}

#[test]
fn spec_015_r6e_window_type_reports_the_detached_plugin_window() {
    assert_eq!(window_type_for_caller_label("main"), Some("main"));
    assert_eq!(window_type_for_caller_label("plugin-demo"), Some("detach"));
    assert_eq!(
        window_type_for_caller_label("plugin-app.tbox.convert"),
        Some("detach")
    );
    // Never fabricate an answer for a window this host does not create.
    assert_eq!(window_type_for_caller_label("dsh"), None);
    assert_eq!(window_type_for_caller_label("plugin-"), None);
    assert_eq!(window_type_for_caller_label("plugin-a/b"), None);
    assert_eq!(window_type_for_caller_label(""), None);

    let (_dir, state, v1_id, _v2_id, _v2_bare_id) = state_with_plugins();
    let sessions = &state.sessions;

    let detached = sessions
        .exec_sync_op_with_caller(
            &v1_id,
            "window/getWindowType",
            json!({}),
            true,
            Some(&format!("plugin-{v1_id}")),
        )
        .unwrap();
    assert_eq!(detached, json!("detach"));

    // A preload caller without a webview label resolves to its own plugin window.
    let preload = sessions
        .exec_sync_op(&v1_id, "window/getWindowType", json!({}), false)
        .unwrap();
    assert_eq!(preload, json!("detach"));

    let launcher = sessions
        .exec_sync_op_with_caller(
            &v1_id,
            "window/getWindowType",
            json!({}),
            true,
            Some("main"),
        )
        .unwrap();
    assert_eq!(launcher, json!("main"));

    let unknown = sessions
        .exec_sync_op_with_caller(&v1_id, "window/getWindowType", json!({}), true, Some("dsh"))
        .unwrap_err();
    assert_eq!(unknown.status, 500, "{unknown:?}");
    assert!(
        unknown.message.contains("dsh"),
        "the error must name the unrecognized label: {unknown:?}"
    );
}

#[test]
fn spec_015_r6e_find_in_page_host_op_reports_not_implemented() {
    let (_dir, state, v1_id, _v2_id, _v2_bare_id) = state_with_plugins();
    let sessions = &state.sessions;

    for op in ["window/findInPage", "window/stopFindInPage"] {
        let err = sessions
            .exec_sync_op_with_caller(&v1_id, op, json!({}), true, Some("plugin-fixture"))
            .unwrap_err();
        assert_eq!(err.status, 501, "{op}: {err:?}");
        assert!(
            err.message.contains("not implemented"),
            "{op} must say it is unimplemented: {err:?}"
        );
    }
}

#[test]
fn spec_015_r6f_display_ops_never_return_placeholder_metrics() {
    let (_dir, state, v1_id, _v2_id, _v2_bare_id) = state_with_plugins();
    let sessions = &state.sessions;

    let point = json!({ "x": 12.0, "y": 34.0 });
    let rect = json!({ "x": 12.0, "y": 34.0, "width": 100.0, "height": 50.0 });
    let cases = [
        ("display/getPrimaryDisplay", json!({})),
        ("display/getAllDisplays", json!({})),
        ("display/getCursorScreenPoint", json!({})),
        ("display/getDisplayNearestPoint", point.clone()),
        ("display/getDisplayMatching", rect.clone()),
        ("display/dipToScreenPoint", point.clone()),
        ("display/screenToDipPoint", point.clone()),
        ("display/dipToScreenRect", rect.clone()),
        ("display/screenToDipRect", rect),
    ];

    // Payload validation runs before the native read, so a malformed request is a 400 on any thread.
    for (op, bad) in [
        (
            "display/getDisplayNearestPoint",
            json!({ "x": "12", "y": 34 }),
        ),
        ("display/dipToScreenPoint", json!({ "x": 12 })),
        (
            "display/getDisplayMatching",
            json!({ "x": 1, "y": 2, "width": 3 }),
        ),
        ("display/screenToDipRect", json!({})),
    ] {
        let err = sessions
            .exec_sync_op_with_caller(&v1_id, op, bad, true, Some("plugin-fixture"))
            .unwrap_err();
        assert_eq!(err.status, 400, "{op}: {err:?}");
    }

    // An unknown display sub-op never reaches the dispatcher for a page caller: the fail-closed gate
    // denies it first (`SPEC-016-R4a`). The dispatcher's own 404 is what a preload caller sees.
    let gated = sessions
        .exec_sync_op_with_caller(
            &v1_id,
            "display/getDisplayByIndex",
            json!({}),
            true,
            Some("plugin-fixture"),
        )
        .unwrap_err();
    assert_eq!(gated.status, 403, "{gated:?}");
    let unknown = sessions
        .exec_sync_op_with_caller(
            &v1_id,
            "display/getDisplayByIndex",
            json!({}),
            false,
            Some("plugin-fixture"),
        )
        .unwrap_err();
    assert_eq!(unknown.status, 404, "{unknown:?}");

    // When the OS read is unavailable (this test thread is not the main thread), every op must fail
    // instead of answering the previous hardcoded 1728x1117 / scaleFactor 2.0 / (0, 0) placeholders.
    let native_readable = aitools_native::display::list_displays().is_ok();
    for (op, payload) in cases {
        let result =
            sessions.exec_sync_op_with_caller(&v1_id, op, payload, true, Some("plugin-fixture"));
        match result {
            Err(err) => {
                assert_eq!(err.status, 500, "{op}: {err:?}");
                assert!(
                    err.message.contains("unavailable"),
                    "{op} must explain that the metrics could not be read: {err:?}"
                );
                assert!(
                    !native_readable,
                    "{op} must not fail while the native read succeeds: {err:?}"
                );
            }
            Ok(value) => {
                assert!(
                    native_readable,
                    "{op} answered metrics while the native read fails"
                );
                for display in display_values(&value) {
                    assert_display_shape(op, display);
                }
            }
        }
    }
}

fn display_values(value: &serde_json::Value) -> Vec<&serde_json::Value> {
    match value {
        serde_json::Value::Array(items) => items.iter().collect(),
        other => vec![other],
    }
}

fn assert_display_shape(op: &str, display: &serde_json::Value) {
    for key in [
        "id",
        "bounds",
        "workArea",
        "workAreaSize",
        "scaleFactor",
        "rotation",
        "label",
    ] {
        assert!(
            display.get(key).is_some(),
            "{op} must expose '{key}': {display}"
        );
    }
    assert!(
        display.get("touchSupport").is_none(),
        "{op} must not report a fabricated touchSupport: {display}"
    );
    let scale = display["scaleFactor"]
        .as_f64()
        .expect("numeric scaleFactor");
    assert!(
        scale.is_finite() && scale > 0.0,
        "{op} must report a real scale factor: {display}"
    );
    for key in ["bounds", "workArea"] {
        let rect = &display[key];
        assert!(
            rect["width"].as_f64().is_some_and(|w| w > 0.0),
            "{op}: {display}"
        );
        assert!(
            rect["height"].as_f64().is_some_and(|h| h > 0.0),
            "{op}: {display}"
        );
    }
    assert!(
        display["label"].as_str().is_some_and(|l| !l.is_empty()),
        "{op} must report the real screen name: {display}"
    );
}

#[test]
fn spec_015_r6g_file_icon_host_op_uses_the_cache_and_invalidates_on_change() {
    use base64::{engine::general_purpose::STANDARD as BASE64_STANDARD, Engine as _};
    use sha2::{Digest, Sha256};

    let (dir, state, v1_id, _v2_id, _v2_bare_id) = state_with_plugins();
    let sessions = &state.sessions;

    let cache_root = dir.path().join("icon-cache");
    sessions.mounts.set_icon_cache_dir(&cache_root);

    // An input that names no icon answers an empty string without touching AppKit.
    for path in ["", dir.path().join("missing.txt").to_str().unwrap()] {
        let value = sessions
            .exec_sync_op_with_caller(
                &v1_id,
                "system/getFileIcon",
                json!({ "path": path }),
                true,
                Some("plugin-fixture"),
            )
            .unwrap();
        assert_eq!(
            value,
            json!(""),
            "unresolvable input {path:?} must be empty"
        );
    }

    // Seed the cache exactly the way the host keys it, then read it back without any native call.
    let icon_file = dir.path().join("note.txt");
    std::fs::write(&icon_file, b"fixture").unwrap();
    let request =
        aitools_native::file_icon::parse_file_icon_request(icon_file.to_str().unwrap()).unwrap();
    let key = aitools_native::file_icon::file_icon_cache_key(&request).unwrap();
    let digest = Sha256::digest(key.as_bytes());
    let name: String = digest.iter().map(|byte| format!("{byte:02x}")).collect();
    let cache_path = cache_root.join("file-icons").join(format!("{name}.png"));
    std::fs::create_dir_all(cache_path.parent().unwrap()).unwrap();
    let cached_png = b"\x89PNG\r\n\x1a\nfixture";
    std::fs::write(&cache_path, cached_png).unwrap();

    let cached = sessions
        .exec_sync_op_with_caller(
            &v1_id,
            "system/getFileIcon",
            json!({ "path": icon_file.to_str().unwrap() }),
            true,
            Some("plugin-fixture"),
        )
        .unwrap();
    assert_eq!(
        cached,
        json!(format!(
            "data:image/png;base64,{}",
            BASE64_STANDARD.encode(cached_png)
        )),
        "a cache hit must answer the cached PNG Data URL"
    );

    // Changing the file invalidates the entry: the host must not answer the stale icon. This test thread
    // cannot render through AppKit, so a miss surfaces as an explicit error rather than a stale answer.
    std::fs::write(&icon_file, b"fixture with more bytes").unwrap();
    let err = sessions
        .exec_sync_op_with_caller(
            &v1_id,
            "system/getFileIcon",
            json!({ "path": icon_file.to_str().unwrap() }),
            true,
            Some("plugin-fixture"),
        )
        .unwrap_err();
    assert_eq!(err.status, 500, "{err:?}");
    assert!(
        err.message.contains("getFileIcon"),
        "the failure must name the op: {err:?}"
    );
}

#[test]
fn spec_016_r4a_unknown_plugins_and_the_preload_bridge_are_fail_closed() {
    let (_dir, state, v1_id, _v2_id, v2_bare_id) = state_with_plugins();
    let sessions = &state.sessions;

    // An unknown plugin id is denied on every op, including permission-free ones.
    for op in ["db/get", "system/getNativeId", "window/showMainWindow"] {
        let err = sessions
            .check_sync_permission("missing-plugin", op)
            .unwrap_err();
        assert_eq!(err.status, 403, "{op}: {err:?}");
    }

    // The preload bridge now runs through the same table: a v2 manifest that declares nothing cannot
    // reach db/get from inside the preload, and an unknown plugin cannot reach system/getNativeId.
    let bridge = sessions.host_bridge_handler_for_test();
    let denied = bridge
        .db_op(&v2_bare_id, "get", json!({ "_id": "doc" }))
        .unwrap_err();
    assert!(
        denied.to_string().contains("403"),
        "preload db/get must be denied: {denied:?}"
    );
    let unknown = bridge
        .system_op("missing-plugin", "getNativeId", json!({}))
        .unwrap_err();
    assert!(
        unknown.to_string().contains("403"),
        "unknown plugin must be denied through the bridge: {unknown:?}"
    );
    // v1 keeps compatibility through the same prior path.
    assert!(bridge.shell_op(&v1_id, "beep", json!({})).is_ok());
}

#[test]
fn spec_016_r4b_unknown_op_and_plugin_share_one_permission_shape() {
    let (_dir, state, v1_id, v2_id, v2_bare_id) = state_with_plugins();
    let sessions = &state.sessions;

    let unknown_op = sessions
        .check_sync_permission(&v1_id, "system/teleport")
        .unwrap_err();
    assert_eq!(unknown_op.status, 403, "{unknown_op:?}");
    assert_eq!(unknown_op.name.as_deref(), Some("permission_denied"));
    assert_eq!(unknown_op.spec, Some("SPEC-016-R4a"));
    assert_eq!(unknown_op.reason, Some("unknown_op"));
    assert!(unknown_op.message.contains("reason: unknown_op"));
    assert!(unknown_op.message.contains("spec: SPEC-016-R4a"));

    let unknown_plugin = sessions
        .check_sync_permission("missing-plugin", "db/get")
        .unwrap_err();
    assert_eq!(unknown_plugin.status, 403, "{unknown_plugin:?}");
    assert_eq!(unknown_plugin.name.as_deref(), Some("permission_denied"));
    assert_eq!(unknown_plugin.spec, Some("SPEC-016-R4a"));
    assert_eq!(unknown_plugin.reason, Some("unknown_plugin"));
    assert!(unknown_plugin
        .message
        .contains("plugin 'missing-plugin' is not loaded"));

    let undeclared = sessions
        .check_sync_permission(&v2_id, "clipboard/readText")
        .unwrap_err();
    assert_eq!(undeclared.name.as_deref(), Some("permission_denied"));
    assert_eq!(undeclared.reason, Some("permission_not_declared"));

    // A known permission-free op stays allowed for the loaded v1 plugin.
    assert!(sessions
        .check_sync_permission(&v1_id, "system/getNativeId")
        .is_ok());
    // The v2 manifest that declares nothing is still denied for a sensitive op.
    let bare = sessions
        .check_sync_permission(&v2_bare_id, "db/get")
        .unwrap_err();
    assert_eq!(bare.reason, Some("permission_not_declared"));
}

#[test]
fn spec_016_r4b_capability_errors_carry_code_spec_and_member() {
    let (_dir, state, v1_id, _v2_id, _v2_bare_id) = state_with_plugins();
    let sessions = &state.sessions;

    let capture = sessions
        .exec_sync_op(&v1_id, "system/screenCapture", json!({}), true)
        .unwrap_err();
    assert_eq!(capture.status, 501, "{capture:?}");
    assert_eq!(capture.name.as_deref(), Some("capability_unavailable"));
    assert_eq!(capture.spec, Some("SPEC-023-R3"));
    assert_eq!(capture.reason, Some("not_implemented"));
    assert!(capture.message.contains("system/screenCapture"));
    assert!(capture.message.contains("SPEC-023-R3"));

    let simulate = sessions
        .exec_sync_op(
            &v1_id,
            "system/simulateMouseMove",
            json!({ "x": 1, "y": 2 }),
            true,
        )
        .unwrap_err();
    assert_eq!(simulate.status, 501, "{simulate:?}");
    assert_eq!(simulate.spec, Some("SPEC-019-R2"));
    assert!(simulate.message.contains("Accessibility"));

    let find = sessions
        .exec_sync_op(&v1_id, "window/findInPage", json!({ "text": "x" }), true)
        .unwrap_err();
    assert_eq!(find.status, 501, "{find:?}");
    assert_eq!(find.name.as_deref(), Some("capability_unavailable"));
    assert_eq!(find.spec, Some("SPEC-015-R6e"));

    // The former clipboard approximation is gone: this member now fails with the input-injection
    // spec instead of hiding the window or returning `true`.
    let typed = sessions
        .exec_sync_op(
            &v1_id,
            "window/hideMainWindowTypeString",
            json!({ "text": "should not be copied" }),
            true,
        )
        .unwrap_err();
    assert_eq!(typed.status, 501, "{typed:?}");
    assert_eq!(typed.name.as_deref(), Some("capability_unavailable"));
    assert_eq!(typed.spec, Some("SPEC-019-R3"));
    assert!(typed.message.contains("no clipboard was written"));

    // The HTTP body carries the same machine-readable fields the shim decorates onto its Error.
    let denied = handle_sync_request_with_session(
        &format!("plugin-{v1_id}"),
        &format!("aitools-sync://{v1_id}/system/teleport"),
        b"{}",
        sessions,
    );
    assert_eq!(denied.status, 403, "{denied:?}");
    let denied_body: serde_json::Value = serde_json::from_slice(&denied.body).unwrap();
    assert_eq!(denied_body["name"], json!("permission_denied"));
    assert_eq!(denied_body["spec"], json!("SPEC-016-R4a"));
    assert_eq!(denied_body["reason"], json!("unknown_op"));

    let unavailable = handle_sync_request_with_session(
        &format!("plugin-{v1_id}"),
        &format!("aitools-sync://{v1_id}/system/screenCapture"),
        b"{}",
        sessions,
    );
    assert_eq!(unavailable.status, 501, "{unavailable:?}");
    let unavailable_body: serde_json::Value = serde_json::from_slice(&unavailable.body).unwrap();
    assert_eq!(unavailable_body["name"], json!("capability_unavailable"));
    assert_eq!(unavailable_body["spec"], json!("SPEC-023-R3"));
    assert_eq!(unavailable_body["reason"], json!("not_implemented"));
    assert!(unavailable_body["message"]
        .as_str()
        .is_some_and(|m| m.contains("system/screenCapture")));
}

#[test]
fn spec_015_r6h_native_id_is_opaque_and_host_answers_replace_the_gaps() {
    let (_dir, state, v1_id, _v2_id, _v2_bare_id) = state_with_plugins();
    let sessions = &state.sessions;

    let id = sessions
        .exec_sync_op(&v1_id, "system/getNativeId", json!({}), true)
        .unwrap();
    let id = id.as_str().expect("native id must be a string");
    assert_eq!(id.len(), 32, "native id must be 16 bytes of hex: {id}");
    assert!(
        id.chars()
            .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()),
        "native id must be lowercase hex: {id}"
    );
    let again = sessions
        .exec_sync_op(&v1_id, "system/getNativeId", json!({}), true)
        .unwrap();
    assert_eq!(
        again.as_str(),
        Some(id),
        "native id must be stable per machine"
    );
    for leaked in [std::env::var("HOSTNAME").ok(), std::env::var("USER").ok()]
        .into_iter()
        .flatten()
    {
        if !leaked.is_empty() {
            assert!(
                !id.contains(&leaked),
                "native id must not echo host identity {leaked:?}"
            );
        }
    }

    sessions.set_app_version("9.8.7-test");
    let version = sessions
        .exec_sync_op(&v1_id, "system/getAppVersion", json!({}), true)
        .unwrap();
    assert_eq!(version.as_str(), Some("9.8.7-test"));

    // A previously silent no-op or clipboard fallback now fails explicitly.
    let capture = sessions
        .exec_sync_op(&v1_id, "system/screenCapture", json!({}), true)
        .unwrap_err();
    assert_eq!(capture.status, 501, "{capture:?}");
    assert_eq!(capture.name.as_deref(), Some("capability_unavailable"));
    let simulate = sessions
        .exec_sync_op(
            &v1_id,
            "system/simulateKeyboardTap",
            json!({ "key": "a" }),
            true,
        )
        .unwrap_err();
    assert_eq!(simulate.status, 501, "{simulate:?}");
    assert_eq!(simulate.name.as_deref(), Some("capability_unavailable"));

    // shellOpenPath resolves the official string contract instead of a boolean or a rejection.
    let opened = sessions
        .exec_sync_op(&v1_id, "shell/openPath", json!({ "path": "/tmp" }), true)
        .unwrap();
    assert_eq!(opened.as_str(), Some(""));
}

#[test]
fn spec_028_r8_sync_errors_record_member_spec_and_hashed_plugin() {
    let (dir, state, v1_id, _v2_id, _v2_bare_id) = state_with_plugins();
    let spool = dir.path().join("error-reports");
    let telemetry = aitools_telemetry::errors::ErrorTelemetry::open(
        aitools_telemetry::errors::ErrorTelemetryConfig {
            capture_stack: false,
            ..aitools_telemetry::errors::ErrorTelemetryConfig::enabled(&spool)
        },
    )
    .unwrap();
    state
        .sessions
        .set_error_telemetry(std::sync::Arc::clone(&telemetry));

    let error = state
        .sessions
        .exec_sync_op(&v1_id, "system/screenCapture", json!({}), true)
        .unwrap_err();
    assert_eq!(error.status, 501);
    telemetry.flush().unwrap();

    let export = aitools_telemetry::errors::export_errors_since(&spool, "1h").unwrap();
    assert_eq!(export.total_events, 1);
    let group = &export.groups[0];
    assert_eq!(group.member, "system/screenCapture");
    assert_eq!(group.spec.as_deref(), Some("SPEC-023-R3"));
    assert!(group.is_stub);
    assert_eq!(group.contexts[0].surface, "host-bridge");
    assert_eq!(group.contexts[0].payload_bytes, 2);
    let hash = group.plugin_id_hash.as_deref().expect("plugin hash");
    assert_eq!(hash.len(), 16);
    assert_ne!(hash, v1_id);
    assert!(!serde_json::to_string(&export).unwrap().contains(&v1_id));
}
