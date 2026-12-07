//! Isolated regressions for missing and invalid indexed plugin sources.
use crate::AitoolsState;
use tempfile::TempDir;

#[test]
fn spec_015_r9_unavailable_cached_main_push_never_executes() {
    for damage in ["missing", "malformed", "changed-id"] {
        let dir = TempDir::new().unwrap();
        let plugin = dir.path().join("cached-push");
        std::fs::create_dir_all(&plugin).unwrap();
        let manifest = r#"{"name":"cached-push","version":"1","preload":"preload.js","features":[{"code":"search","mainPush":true,"cmds":["fixture-query"]}]}"#;
        std::fs::write(plugin.join("plugin.json"), manifest).unwrap();
        std::fs::write(
            plugin.join("preload.js"),
            "window.ztools.onMainPush(() => [{text:'cached'}], () => true);",
        )
        .unwrap();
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
        match damage {
            "missing" => std::fs::remove_file(plugin.join("plugin.json")).unwrap(),
            "malformed" => std::fs::write(plugin.join("plugin.json"), "{").unwrap(),
            _ => std::fs::write(
                plugin.join("plugin.json"),
                manifest.replace("cached-push", "different-id"),
            )
            .unwrap(),
        }
        let scan = state.sessions.sync_plugins_directory(&plugin);
        assert!(!scan.errors.is_empty(), "{damage} missing diagnostic");
        let catalog = state.sessions.indexed_plugin_catalog().unwrap();
        assert!(
            !catalog
                .iter()
                .find(|p| p.id == "cached-push")
                .unwrap()
                .available,
            "{damage} falsely available"
        );
        assert!(state
            .sessions
            .search_index
            .read()
            .unwrap()
            .search_checked("fixture-query")
            .unwrap()
            .iter()
            .all(|hit| hit.plugin_id != "cached-push"));
        assert!(state
            .sessions
            .featured_home_items(36)
            .iter()
            .all(|hit| hit.plugin_id != "cached-push"));
        assert!(state
            .sessions
            .launch_item(
                "search",
                "cached-push",
                "fixture-query",
                None,
                Some("trace"),
                None
            )
            .is_err());
        assert!(
            state
                .sessions
                .query_main_push("fixture-query", "trace")
                .is_empty(),
            "{damage} returned cached results"
        );
        assert!(
            !state
                .sessions
                .select_main_push(
                    "cached-push",
                    "search",
                    "text",
                    "fixture-query",
                    serde_json::json!({})
                )
                .unwrap_or(false),
            "{damage} executed cached selection"
        );
    }
}

#[test]
fn spec_015_r9_unavailable_disable_and_restore() {
    let dir = TempDir::new().unwrap();
    let plugin = dir.path().join("restore-fixture");
    std::fs::create_dir_all(&plugin).unwrap();
    let manifest = r#"{"name":"restore-fixture","version":"1","preload":"preload.js","features":[{"code":"search","mainPush":true,"cmds":["fixture-query"]}]}"#;
    let preload = "window.ztools.onMainPush(() => [{text:'cached'}], () => true);";
    std::fs::write(plugin.join("plugin.json"), manifest).unwrap();
    std::fs::write(plugin.join("preload.js"), preload).unwrap();
    let db = dir.path().join("db");
    let state = AitoolsState::open(&db, None, &[]).unwrap();
    state.sessions.sync_plugins_directory(&plugin);
    assert_eq!(
        state
            .sessions
            .query_main_push("fixture-query", "trace")
            .len(),
        1
    );
    std::fs::remove_file(plugin.join("plugin.json")).unwrap();
    state.sessions.sync_plugins_directory(&plugin);
    assert!(
        !state
            .sessions
            .indexed_plugin_catalog()
            .unwrap()
            .iter()
            .find(|p| p.id == "restore-fixture")
            .unwrap()
            .available
    );
    state
        .sessions
        .set_indexed_plugin_enabled("restore-fixture", false, "trace")
        .unwrap();
    assert!(state
        .sessions
        .set_indexed_plugin_enabled("restore-fixture", true, "trace")
        .is_err());
    drop(state);
    let state = AitoolsState::open(&db, None, &[]).unwrap();
    let missing = state.sessions.indexed_plugin_catalog().unwrap();
    assert!(
        !missing
            .iter()
            .find(|p| p.id == "restore-fixture")
            .unwrap()
            .enabled
    );
    assert!(state
        .sessions
        .set_indexed_plugin_enabled("restore-fixture", true, "trace")
        .is_err());
    std::fs::write(plugin.join("plugin.json"), manifest).unwrap();
    assert_eq!(
        state
            .sessions
            .sync_plugins_directory(&plugin)
            .indexed_plugins,
        1
    );
    state
        .sessions
        .set_indexed_plugin_enabled("restore-fixture", true, "trace")
        .unwrap();
    assert_eq!(
        state
            .sessions
            .query_main_push("fixture-query", "trace")
            .len(),
        1
    );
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
fn spec_015_r9_source_loss_during_main_push_discards_reply() {
    use std::{
        sync::Arc,
        time::{Duration, Instant},
    };
    let dir = TempDir::new().unwrap();
    let plugin = dir.path().join("slow-source");
    std::fs::create_dir_all(&plugin).unwrap();
    std::fs::write(plugin.join("plugin.json"), r#"{"name":"slow-source","version":"1","preload":"preload.js","features":[{"code":"search","mainPush":true,"cmds":["slow-query"]}]}"#).unwrap();
    std::fs::write(plugin.join("preload.js"), "window.ztools.onMainPush(() => {let end=Date.now()+700;while(Date.now()<end){} return [{text:'late'}]});").unwrap();
    let state = AitoolsState::open(dir.path().join("db"), None, &[]).unwrap();
    state.sessions.sync_plugins_directory(&plugin);
    state
        .sessions
        .get_or_load_preload_session("slow-source")
        .unwrap();
    let manager = Arc::clone(&state.sessions);
    let worker = std::thread::spawn(move || manager.query_main_push("slow-query", "trace"));
    let deadline = Instant::now() + Duration::from_secs(2);
    while !crate::plugin_enablement::PluginEnablement::is_busy(
        &state.sessions.plugin_enablement.lock().unwrap(),
        "slow-source",
    ) {
        assert!(Instant::now() < deadline);
        std::thread::yield_now();
    }
    std::fs::remove_file(plugin.join("plugin.json")).unwrap();
    assert!(worker.join().unwrap().is_empty());
}

#[test]
fn spec_015_r9_rescan_span_has_trace_in_blocking_worker() {
    use std::sync::{Arc, Mutex};
    use tracing::{
        field::{Field, Visit},
        span::{Attributes, Id},
        Subscriber,
    };
    use tracing_subscriber::{
        layer::{Context, Layer},
        prelude::*,
        registry::LookupSpan,
    };

    #[derive(Clone)]
    struct Capture(Arc<Mutex<Vec<(String, String)>>>);
    struct Fields(Vec<(String, String)>);
    impl Visit for Fields {
        fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
            self.0.push((field.name().to_owned(), format!("{value:?}")));
        }
    }
    impl<S: Subscriber + for<'a> LookupSpan<'a>> Layer<S> for Capture {
        fn on_new_span(&self, attrs: &Attributes<'_>, _: &Id, _: Context<'_, S>) {
            if attrs.metadata().name() == "plugin_scan" {
                let mut fields = Fields(Vec::new());
                attrs.record(&mut fields);
                self.0.lock().unwrap().extend(fields.0);
            }
        }
    }
    let dir = TempDir::new().unwrap();
    let state = AitoolsState::open(dir.path().join("db"), None, &[]).unwrap();
    let sessions = Arc::clone(&state.sessions);
    let target = dir.path().to_path_buf();
    let fields = Arc::new(Mutex::new(Vec::new()));
    let capture = Capture(Arc::clone(&fields));
    tauri::async_runtime::block_on(async move {
        tauri::async_runtime::spawn_blocking(move || {
            let subscriber = tracing_subscriber::registry().with(capture);
            tracing::subscriber::with_default(subscriber, || {
                crate::plugin_scan::scan_with_trace(&sessions, &target, "worker-trace")
            });
        })
        .await
        .unwrap();
    });
    let fields = fields.lock().unwrap();
    assert!(fields
        .iter()
        .any(|(name, value)| name == "trace_id" && value.contains("worker-trace")));
    assert!(fields
        .iter()
        .any(|(name, value)| name == "plugin_id" && value.contains("system")));
    let ipc = include_str!("lib.rs");
    assert!(ipc.contains("plugin_scan::scan_with_trace(&sessions, &target, &trace_id)"));
}

#[test]
fn spec_015_r9_same_metadata_change_is_rejected_at_execution() {
    let dir = TempDir::new().unwrap();
    let plugin = dir.path().join("same-size");
    std::fs::create_dir_all(&plugin).unwrap();
    let path = plugin.join("plugin.json");
    let manifest = r#"{"name":"same-size","version":"1","preload":"preload.js","features":[{"code":"search","mainPush":true,"cmds":["fixture-query"]}]}"#;
    std::fs::write(&path, manifest).unwrap();
    std::fs::write(
        plugin.join("preload.js"),
        "window.ztools.onMainPush(() => [{text:'cached'}], () => true);",
    )
    .unwrap();
    let state = AitoolsState::open(dir.path().join("db"), None, &[]).unwrap();
    state.sessions.sync_plugins_directory(&plugin);
    assert_eq!(
        state
            .sessions
            .query_main_push("fixture-query", "trace")
            .len(),
        1
    );
    let modified = std::fs::metadata(&path).unwrap().modified().unwrap();
    let changed = manifest.replace("same-size", "diff-size");
    assert_eq!(manifest.len(), changed.len());
    std::fs::write(&path, changed).unwrap();
    std::fs::File::options()
        .write(true)
        .open(&path)
        .unwrap()
        .set_times(std::fs::FileTimes::new().set_modified(modified))
        .unwrap();
    assert!(state
        .sessions
        .query_main_push("fixture-query", "trace")
        .is_empty());
    assert!(state
        .sessions
        .select_main_push(
            "same-size",
            "search",
            "text",
            "fixture-query",
            serde_json::json!({})
        )
        .is_err());
    assert!(state
        .sessions
        .launch_item(
            "search",
            "same-size",
            "fixture-query",
            None,
            Some("trace"),
            None
        )
        .is_err());
}

#[test]
fn spec_015_r9_disable_missing_history_after_restart() {
    let dir = TempDir::new().unwrap();
    let plugin = dir.path().join("lost-fixture");
    std::fs::create_dir_all(&plugin).unwrap();
    std::fs::write(
        plugin.join("plugin.json"),
        r#"{"name":"lost-fixture","version":"1","features":[{"code":"run","cmds":["run"]}]}"#,
    )
    .unwrap();
    let db = dir.path().join("db");
    let state = AitoolsState::open(&db, None, &[]).unwrap();
    state.sessions.sync_plugins_directory(&plugin);
    drop(state);
    std::fs::remove_dir_all(&plugin).unwrap();
    let state = AitoolsState::open(&db, None, &[]).unwrap();
    let catalog = state.sessions.indexed_plugin_catalog().unwrap();
    let item = catalog
        .iter()
        .find(|item| item.id == "lost-fixture")
        .unwrap();
    assert!(item.enabled);
    assert!(!item.available);
    state
        .sessions
        .set_indexed_plugin_enabled("lost-fixture", false, "trace")
        .unwrap();
    assert!(state
        .sessions
        .set_indexed_plugin_enabled("lost-fixture", true, "trace")
        .is_err());
    drop(state);
    let state = AitoolsState::open(&db, None, &[]).unwrap();
    assert!(
        !state
            .sessions
            .indexed_plugin_catalog()
            .unwrap()
            .iter()
            .find(|item| item.id == "lost-fixture")
            .unwrap()
            .enabled
    );
}
