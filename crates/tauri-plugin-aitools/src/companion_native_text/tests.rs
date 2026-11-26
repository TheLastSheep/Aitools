use std::fs;

use aitools_js_bridge::PreloadExecutionMode;

use super::*;
use crate::AitoolsState;

const PLUGIN: &str = "native-list-test";

fn fixture(script: &str) -> (tempfile::TempDir, AitoolsState) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("plugin");
    fs::create_dir(&root).unwrap();
    fs::write(root.join("index.html"), "<!doctype html>").unwrap();
    fs::write(root.join("preload.js"), script).unwrap();
    fs::write(
        root.join("plugin.json"),
        r#"{
        "name":"native-list-test","version":"1.0.0","main":"index.html","preload":"preload.js",
        "features":[
            {"code":"open","cmds":["Exact Alias",{"type":"over","label":"Any text"}]},
            {"code":"doc","cmds":["Open Document"]}
        ]
    }"#,
    )
    .unwrap();
    let state = AitoolsState::open(dir.path().join("db"), None, &[]).unwrap();
    state
        .sessions
        .set_execution_mode(PreloadExecutionMode::PureRustOnly);
    assert_eq!(
        state.sessions.sync_plugins_directory(&root).indexed_plugins,
        1
    );
    (dir, state)
}

#[test]
fn spec_016_native_text_requires_exact_preload_alias() {
    let (_dir, state) = fixture(
        r#"window.exports = {
        open: {mode:'none', args:{enter(action) {return {message: action.type + ':' + action.payload};}}},
        doc: {mode:'doc', args:{enter() {throw Error('must not enter');}}}
    };"#,
    );
    let launch = |feature, query| {
        state.sessions.begin_companion_native_plugin(
            PLUGIN,
            feature,
            query,
            "wake-1",
            NativeRoute::TextOnly,
        )
    };
    for (feature, query) in [
        ("open", "Exact Ali"),
        ("open", "arbitrary"),
        ("missing", "Exact Alias"),
    ] {
        assert!(matches!(
            launch(feature, query),
            Err(PluginError::NotFound(_))
        ));
    }
    assert!(matches!(
        launch("doc", "Open Document"),
        Err(PluginError::InvalidInput(_))
    ));
    assert!(
        matches!(launch("open", "exact alias").unwrap(), NativeText::Complete {message: Some(message)} if message == "text:exact alias")
    );
}

#[test]
fn spec_016_native_list_selection_requires_current_visible_snapshot() {
    let (_dir, state) = fixture(
        r#"window.exports = {open: {mode:'list', args:{
        enter() {return [{title:'Same title',payload:'initial'}];},
        search(action, query) {
            return query === '' ? [] : Array.from({length:8}, (_, i) => ({title:'Same title',payload: query + i}));
        },
        select(action, item) {return {message: action.payload + ':' + item.payload + ':' + item.index};}
    }}};"#,
    );
    let NativeText::List(mut list) = state
        .sessions
        .begin_companion_native_plugin(
            PLUGIN,
            "open",
            "Exact Alias",
            "wake-2",
            NativeRoute::TextOnly,
        )
        .unwrap()
    else {
        panic!("expected list")
    };
    let (initial, rows) = list.snapshot();
    assert_eq!(rows.as_slice(), ["Same title"]);
    list.filter("").unwrap();
    assert!(list.snapshot().1.is_empty());
    list.filter("new").unwrap();
    let (current, rows) = list.snapshot();
    assert_eq!(rows.len(), NATIVE_TEXT_ROWS);
    assert!(list.select(initial, 0).is_err());
    assert!(list.select(current, NATIVE_TEXT_ROWS).is_err());
    assert!(
        matches!(list.select(current, 1).unwrap(), NativeSelection::Complete { message: Some(message) }
        if message == "Exact Alias:new1:1")
    );
    assert!(list.select(current, 0).is_err());
    assert!(list.filter("again").is_err());
    list.close().unwrap();
}

#[test]
fn spec_016_native_text_projects_bounded_plain_messages() {
    let content = format!(" \n\u{202e}{} ", "界".repeat(200));
    let title = plain(&content, TITLE_BYTES).unwrap();
    assert_eq!(title, "界".repeat(TITLE_BYTES / 3));
    assert!(plain("\x00\t\u{2066}", TITLE_BYTES).is_none());
}

#[test]
fn spec_016_native_companion_routes_installed_alias_by_export() {
    use crate::session::NoopWindowController;
    use std::sync::Arc;

    let (_dir, state) = fixture(
        r#"window.exports = {
        open: {mode:'list', args:{enter() {return [{title:'Real list'}];}}},
        doc: {mode:'doc', args:{enter() {return null;}}}
    };"#,
    );
    let controller = Arc::new(NoopWindowController::default());
    state.sessions.set_window_controller(controller.clone());
    let launch = |feature, query, route| {
        state
            .sessions
            .begin_companion_native_plugin(PLUGIN, feature, query, "wake-3", route)
    };
    assert!(matches!(
        launch("open", "Exact Alias", NativeRoute::Automatic).unwrap(),
        NativeText::List(list) if list.snapshot().1 == ["Real list"]
    ));
    assert!(matches!(
        launch("doc", "Open Document", NativeRoute::TextOnly),
        Err(PluginError::InvalidInput(_))
    ));
    assert!(controller.opened_windows.lock().unwrap().is_empty());
    assert!(matches!(
        launch("doc", "Open Document", NativeRoute::Automatic).unwrap(),
        NativeText::Window { .. }
    ));
    assert_eq!(controller.opened_windows.lock().unwrap().len(), 1);
}

#[test]
fn spec_016_companion_completion_alias_invokes_text_not_typed_rule() {
    let (_dir, state) = fixture(
        r#"window.exports = {open: {mode:'none', args:{enter(action) {
            return {message: action.type + ':' + action.payload};
        }}}};"#,
    );
    let launch = |query| {
        state.sessions.begin_companion_native_plugin(
            PLUGIN,
            "open",
            query,
            "wake-completion",
            NativeRoute::Automatic,
        )
    };
    for rejected in ["Exact Ali", "Any text", "arbitrary text"] {
        assert!(matches!(launch(rejected), Err(PluginError::NotFound(_))));
    }
    assert!(matches!(
        launch("Exact Alias").unwrap(),
        NativeText::Complete { message: Some(message) } if message == "text:Exact Alias"
    ));
    state
        .sessions
        .loaded_plugins
        .write()
        .unwrap()
        .get_mut(PLUGIN)
        .unwrap()
        .v1
        .as_mut()
        .unwrap()
        .features[0]
        .cmds
        .retain(|cmd| !matches!(cmd, aitools_core::Cmd::Text(_)));
    assert!(matches!(
        launch("Exact Alias"),
        Err(PluginError::NotFound(_))
    ));
}

#[test]
fn spec_004_r2a_empty_callback_wins_over_returned_rows() {
    let (_dir, state) = fixture(
        r#"window.exports = {open: {mode:'list', args:{
        enter(action, push) {
            push([{title:'Earlier callback'}]);
            push([]);
            return [{title:'Enter return'}];
        },
        search(action, query, push) {
            if (query === 'clear') push([]);
            return [{title:'Search return'}];
        }
    }}};"#,
    );
    let NativeText::List(mut list) = state
        .sessions
        .begin_companion_native_plugin(
            PLUGIN,
            "open",
            "Exact Alias",
            "wake-empty",
            NativeRoute::TextOnly,
        )
        .unwrap()
    else {
        panic!("expected list");
    };
    assert_eq!(
        list.snapshot(),
        (1, vec![]),
        "empty enter push is authoritative"
    );
    list.filter("clear").unwrap();
    assert_eq!(
        list.snapshot(),
        (2, vec![]),
        "empty search push is authoritative"
    );
    list.filter("restore").unwrap();
    assert_eq!(list.snapshot(), (3, vec!["Search return".into()]));
    list.close().unwrap();
}

#[test]
fn spec_004_r2a_empty_selection_refresh_retains_session() {
    let (_dir, state) = fixture(
        r#"window.exports = {open: {mode:'list', args:{
        enter() { return [{title:'Clear',payload:'clear'}]; },
        search() { return [{title:'Complete',payload:'complete'}]; },
        select(action, item, push) {
            if (item.payload === 'clear') {
                push([]);
                return [{title:'Stale return'}];
            }
            return { message: 'Finished' };
        }
    }}};"#,
    );
    let NativeText::List(mut list) = state
        .sessions
        .begin_companion_native_plugin(
            PLUGIN,
            "open",
            "Exact Alias",
            "wake-clear",
            NativeRoute::TextOnly,
        )
        .unwrap()
    else {
        panic!("expected list");
    };
    assert_eq!(list.snapshot(), (1, vec!["Clear".into()]));
    assert!(matches!(
        list.select(1, 0).unwrap(),
        NativeSelection::Retained
    ));
    assert_eq!(
        list.snapshot(),
        (2, vec![]),
        "empty select push must replace previous rows"
    );
    assert!(list.select(1, 0).is_err());
    assert!(list.select(2, 0).is_err());
    list.filter("resume").unwrap();
    assert_eq!(list.snapshot(), (3, vec!["Complete".into()]));
    assert!(
        matches!(list.select(3, 0).unwrap(), NativeSelection::Complete { message: Some(message) } if message == "Finished")
    );
    list.close().unwrap();
}
