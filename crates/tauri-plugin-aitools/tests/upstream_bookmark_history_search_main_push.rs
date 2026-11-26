//! Unmodified upstream `bookmark-history-search` 1.0.0 answering main search through
//! `onMainPush` (`SPEC-015-R8`). Its preload warms Chrome bookmarks and history at
//! load time, and the history reader opens `History` with the bundled `sql.js`
//! WebAssembly, so the load itself hits the sticky `WebAssembly` gap and promotes
//! to the Node tier (`SPEC-015-R2b`). `HOME` and `TMPDIR` point at a fixture, so no
//! real browser data is read and the plugin's temporary copies stay inside it; this
//! is the only test in its binary, so the environment change cannot race.
//! Selection is not exercised: it opens a URL.

use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};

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

fn sqlite(db: &Path, sql: &str) -> bool {
    Command::new("sqlite3")
        .arg(db)
        .arg(sql)
        .status()
        .is_ok_and(|status| status.success())
}

const BOOKMARKS: &str = r#"{"roots":{
  "bookmark_bar":{"type":"folder","name":"bar","children":[
    {"type":"url","name":"Fixture Book","url":"https://fixture.invalid/book"},
    {"type":"url","name":"Unrelated","url":"https://unrelated.invalid/x"}]},
  "other":{"type":"folder","name":"other","children":[]},
  "synced":{"type":"folder","name":"synced","children":[]}}}"#;

#[test]
fn spec_015_r8_unmodified_upstream_bookmark_history_search_pushes_fixture_rows() {
    if !cfg!(target_os = "macos") {
        eprintln!("fixture uses the macOS Chrome profile layout; skipped");
        return;
    }
    let corpus = std::env::var_os("AITOOLS_ZTOOLS_PLUGINS_DIR")
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os("HOME").map(|h| Path::new(&h).join("Desktop/ZTools-plugins/plugins"))
        });
    let Some(source) = corpus
        .map(|dir| dir.join("bookmark-history-search"))
        .filter(|dir| dir.join("plugin.json").is_file())
    else {
        eprintln!("upstream bookmark-history-search corpus absent; skipped");
        return;
    };

    let dir = TempDir::new().unwrap();
    let base = fs::canonicalize(dir.path()).unwrap();
    let home = base.join("home");
    let tmp = base.join("tmp");
    let profile = home.join("Library/Application Support/Google/Chrome/Default");
    fs::create_dir_all(&profile).unwrap();
    fs::create_dir_all(&tmp).unwrap();
    fs::write(profile.join("Bookmarks"), BOOKMARKS).unwrap();
    let history = sqlite(
        &profile.join("History"),
        "create table urls(id integer primary key, url text, title text, visit_count integer, last_visit_time integer);\
         insert into urls(url,title,visit_count,last_visit_time) values\
         ('chrome://settings/fixture','Fixture internal',1,5),\
         ('https://unrelated.invalid/','Nope',1,4),\
         ('https://fixture.invalid/h','Fixture Hist',1,3),\
         ('https://fixture.invalid/notitle','',1,2);",
    );
    if !history {
        eprintln!("sqlite3 unavailable; skipped");
        return;
    }
    // Single test in this binary: no other thread reads HOME or TMPDIR concurrently.
    std::env::set_var("HOME", &home);
    std::env::set_var("TMPDIR", &tmp);

    let plugin = base.join("bookmark-history-search");
    copy_tree(&source, &plugin);
    let before = tree(&plugin);
    let state = AitoolsState::open(base.join("db"), None, &[]).unwrap();
    let result = state.sessions.sync_plugins_directory(&plugin);
    assert!(result.errors.is_empty(), "{:?}", result.errors);

    let groups = state.sessions.query_main_push("Fixture", "bhs-1");
    assert_eq!(groups.len(), 1, "{groups:?}");
    assert_eq!(
        (groups[0].feature_code.as_str(), groups[0].cmd_type),
        ("search", "over")
    );
    let rows: Vec<_> = groups[0]
        .items
        .iter()
        .map(|i| (i.text.as_str(), i.title.as_str()))
        .collect();
    assert_eq!(
        rows,
        [
            (
                "Fixture Book \u{2b50}https://fixture.invalid/book",
                "\u{2b50}https://fixture.invalid/book"
            ),
            (
                "Fixture Hist \u{1f558}https://fixture.invalid/h",
                "\u{1f558}https://fixture.invalid/h"
            ),
            (
                "https://fixture.invalid/notitle \u{1f558}https://fixture.invalid/notitle",
                "\u{1f558}https://fixture.invalid/notitle"
            ),
        ],
        "bookmarks before history, newest history first, internal pages dropped"
    );
    assert_eq!(
        groups[0].items[0].option["url"],
        "https://fixture.invalid/book"
    );
    assert!(groups[0].items.iter().all(|i| i.icon.is_none()));
    assert!(state
        .sessions
        .query_main_push("zzzz-no-visit", "bhs-2")
        .is_empty());
    assert_eq!(before, tree(&plugin), "INV-ZTOOLS-IMMUTABLE");
    let copies: Vec<_> = fs::read_dir(&tmp)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|name| name.starts_with("zt_ch_history_"))
        .collect();
    assert!(
        copies.is_empty(),
        "plugin cleans its History copies: {copies:?}"
    );
}
