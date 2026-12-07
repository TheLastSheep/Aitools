mod host_focus;
mod main_push_selection;
mod settings_entry;
mod theme_contrast;

#[test]
fn spec_000_signed_frame_modes_share_evidence_validation() {
    let probes = [
        include_str!("../../../tests/native/macos/wake_frame_probe.swift"),
        include_str!("../../../tests/native/macos/native_wake_frame_probe.swift"),
    ];
    for probe in probes {
        assert!(probe.contains("--self-test-baseline"));
        assert!(probe.contains("FrameProbe.testFrameEvidence()"));
    }
    let runners = [
        include_str!("../../../tests/native/macos/wake_frame_smoke.py"),
        include_str!("../../../tests/native/macos/signed_native_preview_smoke.py"),
    ];
    for runner in runners {
        assert!(runner.contains("wake_frame_capture.swift"));
        assert!(runner.contains(r#"subprocess.run([probe, "--self-test-baseline"], check=True"#));
    }
}

use std::{fs, sync::Arc};

use aitools_ai::launcher::LauncherDecision;
use aitools_js_bridge::PreloadExecutionMode;
use serde_json::json;
use tempfile::TempDir;

use crate::{plugin_launch::LaunchRequest, AitoolsState, LaunchResult, NoopWindowController};

fn fixture() -> (TempDir, AitoolsState) {
    let dir = TempDir::new().unwrap();
    let plugin = dir.path().join("mixed");
    fs::create_dir(&plugin).unwrap();
    fs::write(
        plugin.join("index.html"),
        "<!doctype html><title>Test</title>",
    )
    .unwrap();
    fs::write(
        plugin.join("plugin.json"),
        json!({
            "name":"mixed", "version":"1.0.0", "main":"index.html", "preload":"preload.js",
            "features":[
                {"code":"items","cmds":["items", {"type":"files", "fileType":"file", "extensions":["png"], "maxLength":2, "label":"PNG files"}, {"type":"img","label":"Image OCR"}]},
                {"code":"folder","cmds":[{"type":"files", "fileType":"directory", "label":"Folder"}]},
                {"code":"headless","cmds":["headless"]},
                {"code":"ui","cmds":["show"]}
            ]
        }).to_string(),
    ).unwrap();
    fs::write(plugin.join("preload.js"), r#"
        window.exports = {
            items: {mode: 'list', args: {
                enter(action, push) { push([{title: action.type, payload: action.payload}]); },
                search(action, word, push) { push([{title: `${action.type}:${word}`, payload: action.payload}]); },
                select(action) { return {message: JSON.stringify(action)}; }
            }},
            headless: {mode: 'none', args: {enter(action) { return {message: action.payload}; }}}
        };
    "#).unwrap();
    let state = AitoolsState::open(dir.path().join("db"), None, &[]).unwrap();
    state
        .sessions
        .set_execution_mode(PreloadExecutionMode::PureRustOnly);
    let result = state.sessions.sync_plugins_directory(&plugin);
    assert!(result.errors.is_empty(), "{:?}", result.errors);
    assert_eq!(result.indexed_plugins, 1);
    (dir, state)
}

#[test]
fn spec_016_r2_reveal_uses_platform_controller_only_for_existing_indexed_targets() {
    let (dir, state) = fixture();
    let plugin = dir.path().join("mixed");
    let canonical = plugin.canonicalize().unwrap();
    let controller = Arc::new(NoopWindowController::default());
    state.sessions.set_window_controller(controller.clone());

    // A real filesystem path from the caller is not itself a catalog ID.
    assert!(!state
        .sessions
        .reveal_in_finder("unknown", plugin.to_str().unwrap())
        .unwrap());
    assert!(state.sessions.reveal_in_finder("mixed", "items").unwrap());
    fs::rename(&plugin, dir.path().join("moved")).unwrap();
    assert!(!state.sessions.reveal_in_finder("mixed", "items").unwrap());

    // APFS rejects invalid UTF-8 with EILSEQ before the adapter is reached.
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::{ffi::OsStrExt, fs::symlink};

        let target = dir
            .path()
            .join(std::ffi::OsStr::from_bytes(b"non-utf8-\xFF"));
        // APFS may reject non-UTF-8 names outright; test lossless dispatch on
        // filesystems that support such a canonical target.
        match fs::create_dir(&target) {
            Ok(()) => {
                symlink(&target, &plugin).unwrap();
                assert!(matches!(
                    state.sessions.reveal_in_finder("mixed", "items"),
                    Err(crate::PluginError::InvalidInput(_))
                ));
            }
            Err(error) if error.kind() == std::io::ErrorKind::InvalidInput => {}
            Err(error) => panic!("could not create the non-UTF-8 fixture: {error}"),
        }
    }
    assert_eq!(
        *controller.shell_actions.lock().unwrap(),
        [(
            "showItemInFolder".to_owned(),
            canonical.to_str().unwrap().to_owned()
        )]
    );
}

#[test]
fn spec_015_r7_mixed_plugin_routes_each_feature_and_retains_launch_action() {
    let (_dir, state) = fixture();
    let result = state
        .sessions
        .launch_item("items", "mixed", "items", Some("plugin"), None, None)
        .unwrap();
    let LaunchResult::ListMode {
        session_id, items, ..
    } = result
    else {
        panic!("{result:?}")
    };
    assert_eq!(items[0].title, "text");
    let filtered = state
        .sessions
        .search_list_mode(&session_id, "mixed", "items", "filter", None)
        .unwrap();
    assert_eq!(filtered.items[0].title, "text:filter");
    assert_eq!(filtered.items[0].payload, json!("items"));
    let selected = state
        .sessions
        .select_list_item(&session_id, "mixed", "items", json!({"title":"text"}), 0)
        .unwrap();
    assert!(selected
        .message
        .as_deref()
        .unwrap()
        .contains(r#""payload":"items""#));
    assert!(state
        .sessions
        .search_list_mode(&session_id, "mixed", "items", "old", None)
        .is_err());
    let headless = state
        .sessions
        .launch_item("headless", "mixed", "headless", None, None, None)
        .unwrap();
    assert!(
        matches!(headless, LaunchResult::ExecutedHeadless { message: Some(text), .. } if text == "headless")
    );
    let ui = state
        .sessions
        .launch_item("ui", "mixed", "show", None, None, None)
        .unwrap();
    assert!(matches!(ui, LaunchResult::OpenedWindow { .. }));
}

#[test]
fn spec_016_r2b_native_file_rules_and_payload_are_end_to_end() {
    let (dir, state) = fixture();
    let as_string = |file: &str| dir.path().join(file).to_string_lossy().into_owned();
    let first = as_string("图片.PNG");
    let second = as_string("next.png");
    let text = as_string("wrong.txt");
    let folder = as_string("folder.png");
    for file in [&first, &second, &text] {
        fs::write(file, "fixture").unwrap();
    }
    fs::create_dir(&folder).unwrap();
    let match_codes = |files: &[String]| {
        let LauncherDecision::DeterministicResults { matches, .. } =
            state.sessions.search_launcher_files(files).unwrap()
        else {
            panic!("Expected deterministic media matches")
        };
        matches
            .into_iter()
            .map(|entry| entry.feature_code)
            .collect::<Vec<_>>()
    };
    let paths = [second.clone(), first.clone()];
    assert_eq!(match_codes(&paths), ["items"]);
    assert_eq!(match_codes(&[folder]), ["folder"]);
    assert!(match_codes(&[first.clone(), text.clone()]).is_empty());
    assert!(match_codes(&[first.clone(), second, first.clone()]).is_empty());
    assert!(state
        .sessions
        .search_launcher_files(&["relative.png".into()])
        .is_err());
    let request = LaunchRequest {
        feature_code: "items",
        plugin_id: "mixed",
        query: "secondary filter",
        kind: None,
        trace_id: None,
        file_paths: Some(&paths),
        image_data_url: None,
        cmd_type: None,
    };
    let result = state.sessions.launch(request, None).unwrap();
    let LaunchResult::ListMode {
        session_id, items, ..
    } = result
    else {
        panic!("{result:?}")
    };
    assert_eq!(items[0].title, "files");
    let payload = &items[0].payload;
    assert_eq!(payload[0]["path"], paths[0]);
    assert_eq!(payload[0]["isFile"], true);
    assert_eq!(payload[0]["isDirectory"], false);
    assert_eq!(payload[1]["name"], "图片.PNG");
    let search = state
        .sessions
        .search_list_mode(&session_id, "mixed", "items", "new filter", None)
        .unwrap();
    assert_eq!(&search.items[0].payload, payload);
    let invalid_paths = [text];
    let invalid = LaunchRequest {
        feature_code: "items",
        plugin_id: "mixed",
        query: "",
        kind: None,
        trace_id: None,
        file_paths: Some(&invalid_paths),
        image_data_url: None,
        cmd_type: None,
    };
    assert!(state.sessions.launch(invalid, None).is_err());
}

#[test]
fn spec_017_r3b_launcher_uses_native_drop_and_latest_search() {
    let drop = include_str!("../../../packages/renderer-svelte/src/lib/nativeFileDrop.ts");
    let launcher = include_str!("../../../packages/renderer-svelte/src/App.svelte");
    let store = include_str!("../../../packages/renderer-svelte/src/stores/launcher.svelte.ts");
    assert!(drop.contains("getCurrentWebview().onDragDropEvent"));
    assert!(launcher.contains("store.setNativeFilePaths(paths)"));
    assert!(store.contains(
        "setPastedFiles(paths.map((path) => ({ path, name: fileNameForChip(path) })), paths)"
    ));
    assert!(store.contains("runSearchForText(\"\", paths)"));
    assert!(launcher.contains("autocorrect=\"off\""));
    assert!(launcher.contains("autocapitalize=\"off\""));
    assert!(launcher.contains("spellcheck={false}"));
    assert!(store.contains("latestSearch.begin()"));
}

#[test]
fn spec_016_r2c_image_search_and_launch_preserve_typed_payload() {
    const IMAGE: &str = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAAAAAA6fptVAAAACklEQVR4nGNoAAAAggCBd81ytgAAAABJRU5ErkJggg==";
    let (_dir, state) = fixture();
    let LauncherDecision::DeterministicResults { matches, .. } =
        state.sessions.search_launcher_image().unwrap()
    else {
        panic!("Image search should return deterministic results");
    };
    assert_eq!(matches.len(), 1);
    assert_eq!(matches[0].feature_code, "items");
    let request = LaunchRequest {
        feature_code: "items",
        plugin_id: "mixed",
        query: "filter only",
        kind: None,
        trace_id: None,
        file_paths: None,
        image_data_url: Some(IMAGE),
        cmd_type: None,
    };
    let LaunchResult::ListMode {
        session_id, items, ..
    } = state.sessions.launch(request, None).unwrap()
    else {
        panic!("Image selection should enter the fixture's real QuickJS list");
    };
    assert_eq!(items[0].title, "img");
    assert_eq!(items[0].payload, IMAGE);
    let filtered = state
        .sessions
        .search_list_mode(&session_id, "mixed", "items", "new filter", None)
        .unwrap();
    assert_eq!(filtered.items[0].title, "img:new filter");
    assert_eq!(filtered.items[0].payload, IMAGE);
    for (code, paths, image) in [
        ("ui", None, IMAGE),
        ("items", Some(&[][..]), IMAGE),
        ("items", None, "not a data URL"),
    ] {
        assert!(state
            .sessions
            .launch(
                LaunchRequest {
                    feature_code: code,
                    plugin_id: "mixed",
                    query: "",
                    kind: None,
                    trace_id: None,
                    file_paths: paths,
                    image_data_url: Some(image),
                    cmd_type: None,
                },
                None
            )
            .is_err());
    }
}

#[test]
fn spec_017_r3c_paste_image_uses_typed_search_and_deferred_encoding() {
    let launcher = include_str!("../../../packages/renderer-svelte/src/App.svelte");
    let store = include_str!("../../../packages/renderer-svelte/src/stores/launcher.svelte.ts");
    let paste = include_str!("../../../packages/renderer-svelte/src/lib/launcherPaste.ts");
    assert!(paste.contains("await store.setPastedImage(image)"));
    assert!(launcher.contains("aria-label=\"清除图片\""));
    assert!(store.contains("runSearchForText(\"\", undefined, true)"));
    let (_, launch) = store.split_once("async function launchHit").unwrap();
    assert!(launch.contains("await encodeLauncherImage(image"));
}

#[test]
fn spec_015_r7a_launch_ipc_defers_work_after_the_host_guard() {
    let ipc = include_str!("launcher_ipc.rs");
    let (_, entry) = ipc.split_once("async fn launch_item").unwrap();
    let checked = entry.find("ensure_host_webview(webview.label())?").unwrap();
    let offloaded = entry.find("spawn_blocking(move ||").unwrap();
    let launch = entry.find(".launch(").unwrap();
    assert!(checked < offloaded && offloaded < launch);
    assert!(include_str!("lib.rs").contains("launcher_ipc::launch_item,"));
}

#[test]
fn spec_016_r2i_search_ipc_defers_work_after_the_host_guard() {
    // SPEC-016-R2i: both per-keystroke search commands must leave Tauri's synchronous
    // command dispatch before touching the index, the session or the list-push sink.
    let search = include_str!("launcher_search.rs");
    let (_, entry) = search.split_once("async fn search_features").unwrap();
    let checked = entry.find("ensure_host_webview(webview.label())?").unwrap();
    let offloaded = entry.find("spawn_blocking(move ||").unwrap();
    let work = entry.find("search_launcher_text").unwrap();
    assert!(checked < offloaded && offloaded < work);
    assert!(!search.contains("pub(crate) fn search_features"));

    let lib = include_str!("lib.rs");
    let (_, list) = lib.split_once("async fn search_list_mode").unwrap();
    let list_checked = list.find("ensure_host_webview(webview.label())?").unwrap();
    let list_offloaded = list.find("spawn_blocking(move ||").unwrap();
    let list_work = list.find(".search_list_mode(").unwrap();
    assert!(list_checked < list_offloaded && list_offloaded < list_work);

    // Command names and registrations are unchanged.
    let build = include_str!("../build.rs");
    assert!(build.contains("\"search_features\""));
    assert!(build.contains("\"search_list_mode\""));
    assert!(lib.contains("launcher_search::search_features,"));
    assert!(lib.contains("            search_list_mode,"));
}

#[test]
fn spec_008_r3a_only_tier3_launch_initializes_and_reuses_the_engine() {
    use std::{path::Path, sync::Arc};

    let (_dir, state) = fixture();
    let sessions = &state.sessions;
    let builtins = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../plugins/builtin");
    let scan = sessions.sync_plugins_directory(&builtins);
    assert!(scan.errors.is_empty(), "{:?}", scan.errors);
    assert!(sessions.wasm_host.initialized_host().is_none());
    assert!(matches!(
        sessions
            .launch_item("headless", "mixed", "headless", None, None, None)
            .unwrap(),
        LaunchResult::ExecutedHeadless { .. }
    ));
    assert!(sessions.wasm_host.initialized_host().is_none());

    let run = || {
        sessions.launch_item(
            "format_json",
            "json-codec",
            r#"{"key":1}"#,
            None,
            None,
            None,
        )
    };
    state.faults.lock().unwrap().inject_wasm_fuel_exhaustion = true;
    assert!(run().is_err());
    assert!(sessions.wasm_host.initialized_host().is_none());
    state.faults.lock().unwrap().inject_wasm_fuel_exhaustion = false;
    let assert_output = || {
        let LaunchResult::WasmResult { output, .. } = run().unwrap() else {
            panic!("expected Wasm output")
        };
        assert_eq!(output["result"]["valid"], true);
    };
    assert_output();
    let engine = sessions.wasm_host.initialized_host().unwrap();
    assert_output();
    assert!(Arc::ptr_eq(
        &engine,
        &sessions.wasm_host.initialized_host().unwrap()
    ));
}

#[test]
fn spec_015_r7b_dismissal_retires_only_the_exact_list_session() {
    use aitools_js_bridge::RecordingListSink;
    use std::sync::Arc;

    let (_dir, state) = fixture();
    let host = &state.sessions;
    let launch = |sink: Arc<RecordingListSink>| {
        let LaunchResult::ListMode { session_id, .. } = host
            .launch(
                LaunchRequest {
                    feature_code: "items",
                    plugin_id: "mixed",
                    query: "items",
                    kind: Some("plugin"),
                    trace_id: Some("dismiss-fixture"),
                    file_paths: None,
                    image_data_url: None,
                    cmd_type: None,
                },
                Some(sink),
            )
            .unwrap()
        else {
            panic!("expected a real QuickJS list session")
        };
        session_id
    };
    let old_sink = Arc::new(RecordingListSink::default());
    let old = launch(old_sink.clone());
    assert_eq!(old_sink.events().len(), 1);
    assert!(!host.dismiss_list_session("mixed", "other", &old).unwrap());
    assert!(!host
        .dismiss_list_session("not-owner", "items", &old)
        .unwrap());
    assert!(host.dismiss_list_session("mixed", "items", &old).unwrap());
    assert!(!host.dismiss_list_session("mixed", "items", &old).unwrap());
    assert!(matches!(
        host.search_list_mode(&old, "mixed", "items", "filter", None),
        Err(crate::PluginError::NotFound(_))
    ));
    assert!(matches!(
        host.select_list_item(&old, "mixed", "items", json!({"title":"stale"}), 0),
        Err(crate::PluginError::NotFound(_))
    ));
    assert!(!host.active_list_sinks.lock().unwrap().contains_key("mixed"));
    assert!(host.preload_sessions.lock().unwrap().contains_key("mixed"));

    let replacement_sink = Arc::new(RecordingListSink::default());
    let replacement = launch(replacement_sink.clone());
    assert_ne!(old, replacement);
    assert!(!host.dismiss_list_session("mixed", "items", &old).unwrap());
    let filtered = host
        .search_list_mode(
            &replacement,
            "mixed",
            "items",
            "new",
            Some(replacement_sink.clone()),
        )
        .unwrap();
    assert_eq!(filtered.items[0].title, "text:new");
    assert_eq!(replacement_sink.events().len(), 2);
    assert_eq!(old_sink.events().len(), 1);
}

#[test]
fn spec_017_r3d_list_dismissal_is_wired_and_selection_is_session_bound() {
    let store = include_str!("../../../packages/renderer-svelte/src/stores/launcher.svelte.ts");
    let app = include_str!("../../../packages/renderer-svelte/src/App.svelte");
    let adapter = include_str!("../../../packages/renderer-svelte/src/lib/listSessionExit.ts");
    let (_, exit) = store.split_once("function exitListToSearch(").unwrap();
    let exit = exit.split("function moveListSelection").next().unwrap();
    assert!(
        exit.find("listSession = null").unwrap() < exit.find("dismissListSession(retired").unwrap()
    );
    let (_, selection) = store.split_once("async function selectListAt(").unwrap();
    let selection = selection
        .split("async function handleFallbackSearchSubmit")
        .next()
        .unwrap();
    assert!(selection.contains("listSession?.session_id === sessionId"));
    assert!(
        selection
            .find("if (!isCurrent() || !listSession) return")
            .unwrap()
            < selection.find("await hideMainWindow()").unwrap()
    );
    assert!(app.contains(
        "!store.subInput) {\n        e.preventDefault();\n        store.exitListToSearch()"
    ));
    assert!(app.contains("aria-label=\"退出列表模式\""));
    assert!(adapter.contains("plugin:aitools|dismiss_list_session"));
}
