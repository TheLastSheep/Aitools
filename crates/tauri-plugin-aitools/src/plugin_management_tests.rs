//! Isolated indexed-plugin management regressions (SPEC-015-R9).
use crate::AitoolsState;
use tempfile::TempDir;

fn fixture() -> (TempDir, String) {
    let dir = TempDir::new().unwrap();
    let plugin = dir.path().join("external").join("fixture");
    std::fs::create_dir_all(&plugin).unwrap();
    std::fs::write(plugin.join("plugin.json"), r#"{"name":"managed-fixture","version":"1.0.0","features":[{"code":"run","cmds":["managedcmd"]}]}"#).unwrap();
    let id = aitools_core::load_plugin_dir(&plugin).unwrap().id;
    (dir, id)
}

#[test]
fn spec_015_r9_catalog_enablement_is_persistent_and_host_guarded() {
    let (dir, id) = fixture();
    let db = dir.path().join("db");
    let state = AitoolsState::open(&db, None, &[]).unwrap();
    assert_eq!(
        state
            .sessions
            .sync_plugins_directory(&dir.path().join("external"))
            .indexed_plugins,
        1
    );
    let document = aitools_core::Document {
        id: "user-data".into(),
        rev: None,
        data: serde_json::json!({"value": 42}),
    };
    state.storage.put_doc(&id, document).unwrap();
    assert!(state
        .sessions
        .search_index
        .read()
        .unwrap()
        .search_checked("managedcmd")
        .unwrap()
        .iter()
        .any(|hit| hit.plugin_id == id));
    state
        .sessions
        .set_indexed_plugin_enabled(&id, false, "test-trace")
        .unwrap();
    assert!(state
        .sessions
        .search_index
        .read()
        .unwrap()
        .search_checked("managedcmd")
        .unwrap()
        .iter()
        .all(|hit| hit.plugin_id != id));
    assert!(state.storage.get_doc(&id, "user-data").unwrap().is_some());
    assert!(state
        .sessions
        .featured_home_items(36)
        .iter()
        .all(|hit| hit.plugin_id != id));
    assert!(
        !state
            .sessions
            .indexed_plugin_catalog()
            .unwrap()
            .iter()
            .find(|p| p.id == id)
            .unwrap()
            .enabled
    );
    assert!(state
        .sessions
        .launch_item("run", &id, "managedcmd", None, Some("test-trace"), None)
        .is_err());
    drop(state);
    let state = AitoolsState::open(&db, None, &[]).unwrap();
    state
        .sessions
        .sync_plugins_directory(&dir.path().join("external"));
    assert!(
        !state
            .sessions
            .indexed_plugin_catalog()
            .unwrap()
            .iter()
            .find(|p| p.id == id)
            .unwrap()
            .enabled
    );
    assert!(state.storage.get_doc(&id, "user-data").unwrap().is_some());
    state
        .sessions
        .set_indexed_plugin_enabled(&id, true, "test-trace")
        .unwrap();
    assert!(state
        .sessions
        .search_index
        .read()
        .unwrap()
        .search_checked("managedcmd")
        .unwrap()
        .iter()
        .any(|hit| hit.plugin_id == id));
    assert!(state
        .sessions
        .featured_home_items(36)
        .iter()
        .any(|hit| hit.plugin_id == id));
    state
        .sessions
        .set_indexed_plugin_enabled(&id, false, "test-trace")
        .unwrap();
    drop(state);
    std::fs::remove_dir_all(dir.path().join("external/fixture")).unwrap();
    let state = AitoolsState::open(&db, None, &[]).unwrap();
    state
        .sessions
        .sync_plugins_directory(&dir.path().join("external"));
    let catalog = state.sessions.indexed_plugin_catalog().unwrap();
    let missing = catalog.iter().find(|p| p.id == id).unwrap();
    assert!(!missing.available);
    assert!(!missing.enabled);
}

#[test]
fn spec_015_r9_busy_and_conflicting_plugins_are_not_replaced() {
    let (dir, id) = fixture();
    let state = AitoolsState::open(dir.path().join("db"), None, &[]).unwrap();
    let external = dir.path().join("external");
    state.sessions.sync_plugins_directory(&external);
    let permit = state.sessions.plugin_enablement.enter(&id).unwrap();
    assert!(state
        .sessions
        .set_indexed_plugin_enabled(&id, false, "test")
        .is_err());
    assert!(
        state
            .sessions
            .indexed_plugin_catalog()
            .unwrap()
            .iter()
            .find(|p| p.id == id)
            .unwrap()
            .enabled
    );
    drop(permit);
    state
        .sessions
        .set_indexed_plugin_enabled(&id, false, "test")
        .unwrap();
    assert!(state.sessions.plugin_enablement.enter(&id).is_err());
    let other = dir.path().join("other");
    std::fs::create_dir_all(&other).unwrap();
    std::fs::copy(
        external.join("fixture/plugin.json"),
        other.join("plugin.json"),
    )
    .unwrap();
    let scan = state.sessions.sync_plugins_directory(&other);
    assert_eq!(scan.indexed_plugins, 0);
    assert_eq!(scan.errors.len(), 1);
    let builtins = dir.path().join("builtins");
    std::fs::create_dir_all(builtins.join("builtin")).unwrap();
    std::fs::write(builtins.join("builtin/plugin.json"), r#"{"name":"builtin-fixture","version":"1.0.0","features":[{"code":"run","cmds":["builtin"]}]}"#).unwrap();
    let builtin_id = aitools_core::load_plugin_dir(&builtins.join("builtin"))
        .unwrap()
        .id;
    state.sessions.sync_builtin_plugins_directory(&builtins);
    assert!(state
        .sessions
        .set_indexed_plugin_enabled(&builtin_id, false, "test")
        .is_err());
}

#[test]
fn spec_017_r3h_indexed_plugin_management_is_host_guarded() {
    assert!(crate::plugin_catalog::ensure_management_host("main").is_ok());
    assert!(crate::plugin_catalog::ensure_management_host("dsh").is_ok());
    assert!(crate::plugin_catalog::ensure_management_host("plugin-guest").is_err());
    assert!(crate::plugin_catalog::ensure_management_host("other").is_err());
    let commands = include_str!("plugin_catalog.rs");
    assert_eq!(
        commands
            .matches("ensure_management_host(webview.label())?")
            .count(),
        2
    );
    let guest = include_str!("../permissions/guest-sandbox.toml");
    assert!(!guest.contains("indexed-plugin-catalog"));
    assert!(!guest.contains("set-indexed-plugin-enabled"));
}

#[test]
fn spec_015_r9_main_push_is_disabled_and_user_files_unchanged() {
    let dir = TempDir::new().unwrap();
    let plugin = dir.path().join("pushy");
    std::fs::create_dir(&plugin).unwrap();
    let manifest = r#"{"name":"pushy","version":"1.0.0","preload":"preload.js","features":[{"code":"search","mainPush":true,"cmds":["fixture-query"]}]}"#;
    let preload = r#"window.ztools.onMainPush(() => [{text:'hello'}], () => true);"#;
    std::fs::write(plugin.join("plugin.json"), manifest).unwrap();
    std::fs::write(plugin.join("preload.js"), preload).unwrap();
    let state = AitoolsState::open(dir.path().join("db"), None, &[]).unwrap();
    assert_eq!(
        state
            .sessions
            .sync_plugins_directory(&plugin)
            .indexed_plugins,
        1
    );
    assert_eq!(
        state
            .sessions
            .query_main_push("fixture-query", "trace")
            .len(),
        1
    );
    state
        .sessions
        .set_indexed_plugin_enabled("pushy", false, "trace")
        .unwrap();
    assert!(state
        .sessions
        .query_main_push("fixture-query", "trace")
        .is_empty());
    assert!(!state
        .sessions
        .select_main_push(
            "pushy",
            "search",
            "text",
            "fixture-query",
            serde_json::json!({})
        )
        .unwrap());
    assert_eq!(
        std::fs::read_to_string(plugin.join("plugin.json")).unwrap(),
        manifest
    );
    assert_eq!(
        std::fs::read_to_string(plugin.join("preload.js")).unwrap(),
        preload
    );
}

#[test]
fn spec_015_r9_inflight_and_disable_are_serialized_across_threads() {
    use std::sync::{mpsc, Arc};
    let (dir, id) = fixture();
    let state = AitoolsState::open(dir.path().join("db"), None, &[]).unwrap();
    state
        .sessions
        .sync_plugins_directory(&dir.path().join("external"));
    let manager = Arc::clone(&state.sessions);
    let worker_id = id.clone();
    let (ready_tx, ready_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let worker = std::thread::spawn(move || {
        let _permit = manager.plugin_enablement.enter(&worker_id).unwrap();
        ready_tx.send(()).unwrap();
        release_rx.recv().unwrap();
    });
    ready_rx.recv().unwrap();
    assert!(state
        .sessions
        .set_indexed_plugin_enabled(&id, false, "trace")
        .is_err());
    release_tx.send(()).unwrap();
    worker.join().unwrap();
    state
        .sessions
        .set_indexed_plugin_enabled(&id, false, "trace")
        .unwrap();
    assert!(state.sessions.plugin_enablement.enter(&id).is_err());
}

#[test]
fn spec_015_r9_active_list_rejects_disable_until_exit() {
    let dir = TempDir::new().unwrap();
    let plugin = dir.path().join("list-fixture");
    std::fs::create_dir_all(&plugin).unwrap();
    std::fs::write(plugin.join("plugin.json"), r#"{"name":"list-fixture","version":"1","preload":"preload.js","features":[{"code":"run","cmds":["run"]}]}"#).unwrap();
    std::fs::write(
        plugin.join("preload.js"),
        r#"window.exports={run:{mode:'list',args:{enter:(_a,cb)=>cb([{title:'row'}])}}};"#,
    )
    .unwrap();
    let state = AitoolsState::open(dir.path().join("db"), None, &[]).unwrap();
    state.sessions.sync_plugins_directory(&plugin);
    let result = state
        .sessions
        .launch_item("run", "list-fixture", "run", None, Some("test"), None)
        .unwrap();
    let crate::LaunchResult::ListMode { session_id, .. } = result else {
        panic!("expected list")
    };
    assert!(state
        .sessions
        .set_indexed_plugin_enabled("list-fixture", false, "test")
        .is_err());
    assert!(state
        .sessions
        .dismiss_list_session("list-fixture", "run", &session_id)
        .unwrap());
    state
        .sessions
        .set_indexed_plugin_enabled("list-fixture", false, "test")
        .unwrap();
    assert!(state
        .sessions
        .get_or_load_preload_session("list-fixture")
        .is_err());
}

#[test]
fn spec_015_r9_live_and_hidden_windows_are_busy() {
    use std::sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    };
    struct Window(AtomicBool);
    impl crate::HostWindowController for Window {
        fn open_plugin_window(&self, _: crate::PluginWindowSpec<'_>) -> crate::Result<String> {
            Ok("fixture".into())
        }
        fn close_plugin_window(&self, _: &str) -> crate::Result<()> {
            Ok(())
        }
        fn hide_main_window(&self) -> crate::Result<()> {
            Ok(())
        }
        fn show_main_window(&self) -> crate::Result<()> {
            Ok(())
        }
        fn set_expand_height(&self, _: f64) -> crate::Result<()> {
            Ok(())
        }
        fn emit_event(&self, _: &str, _: serde_json::Value) {}
        fn eval_plugin_lifecycle(
            &self,
            _: &str,
            _: &str,
            _: serde_json::Value,
            _: serde_json::Value,
        ) {
        }
        fn show_notification(&self, _: &str, _: &str, _: Option<&str>) -> crate::Result<()> {
            Ok(())
        }
        fn open_external(&self, _: &str) -> crate::Result<()> {
            Ok(())
        }
        fn open_path(&self, _: &str) -> crate::Result<()> {
            Ok(())
        }
        fn show_item_in_folder(&self, _: &str) -> crate::Result<()> {
            Ok(())
        }
        fn beep(&self) {}
        fn show_open_dialog(&self, _: &serde_json::Value) -> crate::Result<Option<Vec<String>>> {
            Ok(None)
        }
        fn show_save_dialog(&self, _: &serde_json::Value) -> crate::Result<Option<String>> {
            Ok(None)
        }
        fn has_plugin_window(&self, _: &str) -> bool {
            self.0.load(Ordering::SeqCst)
        }
    }
    let (dir, id) = fixture();
    let state = AitoolsState::open(dir.path().join("db"), None, &[]).unwrap();
    state
        .sessions
        .sync_plugins_directory(&dir.path().join("external"));
    let window = Arc::new(Window(AtomicBool::new(true)));
    state.sessions.set_window_controller(window.clone());
    assert!(state
        .sessions
        .set_indexed_plugin_enabled(&id, false, "test")
        .is_err());
    window.0.store(false, Ordering::SeqCst);
    state
        .sessions
        .set_indexed_plugin_enabled(&id, false, "test")
        .unwrap();
}

#[test]
fn spec_015_r9_active_main_push_worker_blocks_disable() {
    use std::sync::Arc;
    use std::time::{Duration, Instant};
    let dir = TempDir::new().unwrap();
    let plugin = dir.path().join("slow-push");
    std::fs::create_dir(&plugin).unwrap();
    std::fs::write(plugin.join("plugin.json"), r#"{"name":"slow-push","version":"1","preload":"preload.js","features":[{"code":"search","mainPush":true,"cmds":["slow-query"]}]}"#).unwrap();
    std::fs::write(plugin.join("preload.js"), r#"window.ztools.onMainPush(() => {let end=Date.now()+700; while(Date.now()<end){} return [{text:'done'}]});"#).unwrap();
    let state = AitoolsState::open(dir.path().join("db"), None, &[]).unwrap();
    state.sessions.sync_plugins_directory(&plugin);
    state
        .sessions
        .get_or_load_preload_session("slow-push")
        .unwrap();
    let manager = Arc::clone(&state.sessions);
    let worker = std::thread::spawn(move || manager.query_main_push("slow-query", "test"));
    let deadline = Instant::now() + Duration::from_secs(2);
    while !crate::plugin_enablement::PluginEnablement::is_busy(
        &state.sessions.plugin_enablement.lock().unwrap(),
        "slow-push",
    ) {
        assert!(
            Instant::now() < deadline,
            "worker did not acquire admission"
        );
        std::thread::yield_now();
    }
    assert!(state
        .sessions
        .set_indexed_plugin_enabled("slow-push", false, "test")
        .is_err());
    assert_eq!(worker.join().unwrap().len(), 1);
    state
        .sessions
        .set_indexed_plugin_enabled("slow-push", false, "test")
        .unwrap();
    assert!(state
        .sessions
        .query_main_push("slow-query", "test")
        .is_empty());
}
