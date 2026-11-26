use std::fs;

use aitools_js_bridge::PreloadExecutionMode;

use super::*;
use crate::AitoolsState;

#[test]
fn spec_016_native_regex_revalidates_declared_match_and_exact_payload() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("plugin");
    fs::create_dir(&root).unwrap();
    fs::write(
        root.join("plugin.json"),
        r#"{"name":"regex-test","version":"1.0.0","preload":"preload.js","features":[
        {"code":"calc","cmds":["1+1",{"type":"regex","label":"Calculate","match":"/^ *[0-9]+[+][0-9]+$/"}]},
        {"code":"any","cmds":[{"type":"over","label":"Any text"}]}
        ]}"#,
    )
    .unwrap();
    fs::write(
        root.join("preload.js"),
        "window.exports = {calc: {mode:'none', args:{enter(action) {return {message: action.type + ':' + action.payload};}}}};",
    )
    .unwrap();
    let state = AitoolsState::open(dir.path().join("db"), None, &[]).unwrap();
    let sessions = &state.sessions;
    sessions.set_execution_mode(PreloadExecutionMode::PureRustOnly);
    assert_eq!(sessions.sync_plugins_directory(&root).indexed_plugins, 1);
    let enter = |feature, query| {
        sessions.begin_companion_native_regex("regex-test", feature, query, "native-wake-1-1")
    };
    for (feature, query) in [
        ("calc", "1+1"),
        ("calc", "unrelated"),
        ("any", "2+3"),
        ("missing", "2+3"),
    ] {
        assert!(matches!(
            enter(feature, query),
            Err(PluginError::NotFound(_))
        ));
    }
    assert!(
        matches!(enter("calc", " 2+3").unwrap(), NativeText::Complete {message: Some(message)} if message == "regex: 2+3")
    );
    assert!(sessions
        .begin_companion_native_plugin(
            "regex-test",
            "calc",
            "2+3",
            "native-wake-1-1",
            NativeRoute::Automatic
        )
        .is_err());
}
