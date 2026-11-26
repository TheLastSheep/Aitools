use std::{fs, path::Path};

use aitools_js_bridge::PreloadExecutionMode;
use serde_json::{json, Value};
use tempfile::TempDir;

use super::{match_cmd_type, normalize_items, MAX_ITEMS};
use crate::{AitoolsState, PluginError};

fn fixture() -> (TempDir, AitoolsState) {
    let dir = TempDir::new().unwrap();
    let plugin = dir.path().join("pushy");
    fs::create_dir(&plugin).unwrap();
    fs::write(plugin.join("logo.png"), b"\x89PNG\r\n\x1a\n").unwrap();
    fs::write(dir.path().join("escape.png"), b"\x89PNG\r\n\x1a\n").unwrap();
    fs::write(
        plugin.join("plugin.json"),
        json!({
            "name": "pushy", "pluginName": "Pushy", "version": "1.0.0", "preload": "preload.js",
            "logo": "logo.png",
            "features": [
                {"code": "search", "explain": "Search", "mainPush": "ture",
                 "cmds": [{"type": "over", "maxLength": 10, "exclude": "/[\\\\/]/", "label": "Search"}]},
                {"code": "bookmarks", "explain": "Bookmarks", "mainPush": true, "cmds": ["书签"]},
                {"code": "plain", "explain": "Plain", "cmds": ["书签"]}
            ]
        })
        .to_string(),
    )
    .unwrap();
    fs::write(
        plugin.join("preload.js"),
        r#"
        window.exports = {
            search: {mode: 'list', args: {select() { return true; }}}
        };
        window.ztools.onMainPush(({code, type, payload}) => {
            if (code !== 'search') return [{text: `${code}:${type}:${payload}`}, 'not-an-object'];
            const data = [
                {text: 'inside', icon: 'logo.png', url: 'u1'},
                {text: 'escape', icon: '../escape.png'},
                {text: 'file-url', icon: 'file:///etc/hosts'},
                {text: 'remote', title: 'sub', icon: 'https://example.invalid/i.png'},
            ];
            for (let i = 0; i < 30; i++) data.push({text: `extra ${i}`});
            return {type: 'list', data};
        }, ({option}) => option && option.enter === true ? true : 'yes');
    "#,
    )
    .unwrap();
    let state = AitoolsState::open(dir.path().join("db"), None, &[]).unwrap();
    state
        .sessions
        .set_execution_mode(PreloadExecutionMode::PureRustOnly);
    let result = state.sessions.sync_plugins_directory(&plugin);
    assert!(result.errors.is_empty(), "{:?}", result.errors);
    (dir, state)
}

fn snapshot(root: &Path) -> Vec<(String, Vec<u8>)> {
    let mut out: Vec<_> = fs::read_dir(root)
        .unwrap()
        .map(|entry| {
            let path = entry.unwrap().path();
            (path.display().to_string(), fs::read(&path).unwrap())
        })
        .collect();
    out.sort();
    out
}

#[test]
fn spec_015_r8_main_push_queries_only_matching_features_with_bounds() {
    let (dir, state) = fixture();
    let before = snapshot(&dir.path().join("pushy"));

    let groups = state.sessions.query_main_push("shuqian", "t-1");
    let kinds: Vec<_> = groups
        .iter()
        .map(|g| (g.feature_code.as_str(), g.cmd_type))
        .collect();
    assert_eq!(kinds, [("search", "over"), ("bookmarks", "text")]);

    let search = &groups[0];
    assert_eq!(search.plugin_id, "pushy");
    assert_eq!(search.explain, "Search");
    assert_eq!(search.items.len(), MAX_ITEMS);
    let inside = &search.items[0];
    assert!(inside
        .icon
        .as_deref()
        .is_some_and(|icon| icon.starts_with("aitools-plugin://")));
    assert_eq!(
        inside.option,
        json!({"text": "inside", "icon": "logo.png", "url": "u1"})
    );
    assert_eq!(search.items[1].icon, None, "path escaping the plugin root");
    assert_eq!(search.items[2].icon, None, "file: URL");
    assert_eq!(
        search.items[3].icon.as_deref(),
        Some("https://example.invalid/i.png")
    );
    assert_eq!(search.items[3].title, "sub");

    let bookmarks = &groups[1];
    assert_eq!(bookmarks.items.len(), 1, "non-object items are dropped");
    assert_eq!(bookmarks.items[0].text, "bookmarks:text:shuqian");

    let long = state
        .sessions
        .query_main_push("this query is far too long", "t-2");
    assert!(long.is_empty(), "{long:?}");
    let excluded = state.sessions.query_main_push("a/b", "t-3");
    assert!(excluded.is_empty(), "{excluded:?}");
    assert!(state.sessions.query_main_push("  ", "t-4").is_empty());

    assert_eq!(before, snapshot(&dir.path().join("pushy")));
}

#[test]
fn spec_015_r8_main_push_select_uses_only_the_select_callback() {
    let (_dir, state) = fixture();
    let sessions = &state.sessions;
    assert!(sessions
        .select_main_push("pushy", "search", "over", "q", json!({"enter": true}))
        .unwrap());
    // `exports.search.args.select` returns true, but must not be consulted, and a
    // truthy non-`true` callback result does not enter.
    assert!(!sessions
        .select_main_push("pushy", "search", "over", "q", json!({"enter": false}))
        .unwrap());
    assert!(matches!(
        sessions.select_main_push("pushy", "plain", "text", "q", json!({})),
        Err(PluginError::InvalidInput(_))
    ));
    assert!(matches!(
        sessions.select_main_push("pushy", "search", "files", "q", json!({})),
        Err(PluginError::InvalidInput(_))
    ));
    assert!(matches!(
        sessions.select_main_push("missing", "search", "over", "q", json!({})),
        Err(PluginError::InvalidInput(_))
    ));
}

#[test]
fn spec_015_r8_normalizes_only_supported_shapes() {
    let root = TempDir::new().unwrap();
    let never = |_: &Path| -> Option<String> { panic!("no local icon expected") };
    assert!(normalize_items(&json!({"type": "doc", "data": [{}]}), root.path(), never).is_empty());
    assert!(normalize_items(&json!("text"), root.path(), never).is_empty());
    let big = "x".repeat(200 * 1024);
    let items = normalize_items(
        &json!([{"text": big}, {"text": big}, {"text": 7}]),
        root.path(),
        never,
    );
    assert_eq!(items.len(), 1, "second item exceeds the group byte bound");
    let numeric = normalize_items(&json!([{"text": 7}]), root.path(), never);
    assert_eq!(numeric[0].text, "7");
    assert_eq!(numeric[0].option, json!({"text": 7}));
    let _: Value = serde_json::to_value(&numeric[0]).unwrap();
}

#[test]
fn spec_015_r8_text_cmds_match_both_ways_and_by_pinyin() {
    use aitools_core::Cmd;
    let cmds = [Cmd::Text("书签".into())];
    for query in ["书", "书签搜索", "shuqian", "sq"] {
        assert_eq!(match_cmd_type(&cmds, query, None), Some("text"), "{query}");
    }
    assert_eq!(match_cmd_type(&cmds, "zzz", None), None);
    assert_eq!(match_cmd_type(&cmds, "zzz", Some("over")), Some("over"));
    assert_eq!(match_cmd_type(&cmds, "zzz", Some("fuzzy")), None);
}

fn copy_tree(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_tree(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), target).unwrap();
        }
    }
}

/// Unmodified upstream `url-to-app` 1.5.0: `{type:'list'}` result, preset data-URI icon.
/// Skips when the upstream corpus is absent; selection is not exercised (it launches apps).
#[test]
fn spec_015_r8_unmodified_upstream_url_to_app_pushes_into_main_search() {
    let corpus = std::env::var_os("AITOOLS_ZTOOLS_PLUGINS_DIR")
        .map(std::path::PathBuf::from)
        .or_else(|| {
            std::env::var_os("HOME").map(|h| Path::new(&h).join("Desktop/ZTools-plugins/plugins"))
        });
    let Some(source) = corpus
        .map(|dir| dir.join("url-to-app"))
        .filter(|dir| dir.join("plugin.json").is_file())
    else {
        eprintln!("upstream url-to-app corpus absent; skipped");
        return;
    };
    let dir = TempDir::new().unwrap();
    let plugin = dir.path().join("url-to-app");
    copy_tree(&source, &plugin);
    let before = snapshot(&plugin);
    let state = AitoolsState::open(dir.path().join("db"), None, &[]).unwrap();
    state
        .sessions
        .set_execution_mode(PreloadExecutionMode::PureRustOnly);
    let result = state.sessions.sync_plugins_directory(&plugin);
    assert!(result.errors.is_empty(), "{:?}", result.errors);

    let groups = state
        .sessions
        .query_main_push("https://pan.baidu.com/s/1abcDEF", "upstream-1");
    assert_eq!(groups.len(), 1, "{groups:?}");
    assert_eq!(
        (groups[0].feature_code.as_str(), groups[0].cmd_type),
        ("open", "over")
    );
    let item = &groups[0].items[0];
    assert!(item.text.starts_with("打开 百度网盘"), "{}", item.text);
    assert!(item
        .icon
        .as_deref()
        .is_some_and(|i| i.starts_with("data:image/png")));
    assert_eq!(item.option["url"], json!("https://pan.baidu.com/s/1abcDEF"));
    assert!(state
        .sessions
        .query_main_push("no link here", "upstream-2")
        .is_empty());
    assert_eq!(before, snapshot(&plugin));
}

fn launch_with(
    state: &AitoolsState,
    cmd_type: &str,
    file_paths: Option<&[String]>,
) -> crate::Result<crate::LaunchResult> {
    state.sessions.launch(
        crate::plugin_launch::LaunchRequest {
            feature_code: "search",
            plugin_id: "pushy",
            query: "q",
            kind: None,
            trace_id: Some("t-cmd"),
            file_paths,
            image_data_url: None,
            cmd_type: Some(cmd_type),
        },
        None,
    )
}

#[test]
fn spec_015_r8_main_push_entry_uses_the_matched_cmd_type() {
    use crate::plugin_launch::enter_action;
    let (_dir, state) = fixture();
    let plugin = state.sessions.loaded_plugin("pushy").unwrap();
    assert_eq!(
        enter_action(&plugin, "search", "\u{4e66}", None)["type"],
        "over",
        "inferred when the launcher sends no matched type"
    );
    assert_eq!(
        enter_action(&plugin, "search", "\u{4e66}", Some("text")),
        json!({"code": "search", "type": "text", "payload": "\u{4e66}", "from": "main"})
    );
    assert!(matches!(
        launch_with(&state, "files", None),
        Err(PluginError::InvalidInput(_))
    ));
    let paths = ["/nonexistent/aitools-cmd-type".to_owned()];
    assert!(matches!(
        launch_with(&state, "text", Some(&paths)),
        Err(PluginError::InvalidInput(_))
    ));
}
