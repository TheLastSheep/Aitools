//! Unmodified upstream `bookmarks` 2.1.2 answering main search through `onMainPush`
//! (`SPEC-015-R8`). The plugin reads Chrome's `Bookmarks` file under
//! `getPath('appData')`, so this binary points `HOME` at a fixture profile and never
//! reads the real browser data. It is the only test in its own process, so changing
//! `HOME` cannot race another test. Selection is not exercised: it opens a browser.

use std::{
    fs,
    path::{Path, PathBuf},
};

use aitools_js_bridge::PreloadExecutionMode;
use serde_json::json;
use tauri_plugin_aitools::AitoolsState;
use tempfile::TempDir;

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

fn snapshot(root: &Path, out: &mut Vec<(PathBuf, Vec<u8>)>) {
    for entry in fs::read_dir(root).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            snapshot(&path, out);
        } else {
            out.push((path.clone(), fs::read(&path).unwrap()));
        }
    }
    out.sort();
}

fn tree(root: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    let mut out = Vec::new();
    snapshot(root, &mut out);
    out
}

fn bookmark(name: &str, url: &str) -> serde_json::Value {
    json!({"type": "url", "name": name, "url": url, "date_added": "13300000000000000"})
}

#[test]
fn spec_015_r8_unmodified_upstream_bookmarks_pushes_fixture_bookmarks() {
    let corpus = std::env::var_os("AITOOLS_ZTOOLS_PLUGINS_DIR")
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os("HOME").map(|h| Path::new(&h).join("Desktop/ZTools-plugins/plugins"))
        });
    let Some(source) = corpus
        .map(|dir| dir.join("bookmarks"))
        .filter(|dir| dir.join("plugin.json").is_file())
    else {
        eprintln!("upstream bookmarks corpus absent; skipped");
        return;
    };

    let dir = TempDir::new().unwrap();
    let home = fs::canonicalize(dir.path()).unwrap().join("home");
    let chrome = home.join("Library/Application Support/Google/Chrome/Default");
    fs::create_dir_all(&chrome).unwrap();
    let mut many: Vec<_> = (0..8)
        .map(|i| {
            bookmark(
                &format!("Fixture doc {i}"),
                &format!("https://fixture.invalid/doc/{i}"),
            )
        })
        .collect();
    many.push(bookmark("aitools 手册", "https://fixture.invalid/aitools"));
    fs::write(
        chrome.join("Bookmarks"),
        json!({"roots": {
            "bookmark_bar": {"type": "folder", "children": [
                {"type": "folder", "name": "工作", "children": many}
            ]},
            "other": {"type": "folder", "children": []},
            "synced": {"type": "folder", "children": []}
        }})
        .to_string(),
    )
    .unwrap();
    // Single test in this binary: no other thread reads HOME concurrently.
    std::env::set_var("HOME", &home);

    let plugin = dir.path().join("bookmarks");
    copy_tree(&source, &plugin);
    let before = tree(&plugin);
    let state = AitoolsState::open(dir.path().join("db"), None, &[]).unwrap();
    state
        .sessions
        .set_execution_mode(PreloadExecutionMode::PureRustOnly);
    let result = state.sessions.sync_plugins_directory(&plugin);
    assert!(result.errors.is_empty(), "{:?}", result.errors);

    let single = state.sessions.query_main_push("aitools", "bm-1");
    assert_eq!(single.len(), 1, "{single:?}");
    assert_eq!(
        (single[0].feature_code.as_str(), single[0].cmd_type),
        ("search", "over")
    );
    let row = &single[0].items[0];
    assert_eq!(row.text, "aitools 手册 https://fixture.invalid/aitools");
    assert_eq!(row.title, "「工作」https://fixture.invalid/aitools");
    assert_eq!(row.option["browser"], json!("chrome"));
    assert!(
        row.icon
            .as_deref()
            .is_some_and(|icon| icon.starts_with("aitools-plugin://")),
        "plugin-root chrome.png is served: {:?}",
        row.icon
    );

    let overflow = state.sessions.query_main_push("Fixture doc", "bm-2");
    let items = &overflow[0].items;
    assert_eq!(items.len(), 6, "upstream caps at six rows");
    assert_eq!(items[5].text, "共搜索到 8 条书签，查看更多...");
    assert_eq!(items[5].icon, None);

    assert!(state
        .sessions
        .query_main_push("nothing matches this", "bm-3")
        .is_empty());
    let too_long = "x".repeat(41);
    assert!(
        state.sessions.query_main_push(&too_long, "bm-4").is_empty(),
        "maxLength 40"
    );
    assert_eq!(before, tree(&plugin), "INV-ZTOOLS-IMMUTABLE");
}
