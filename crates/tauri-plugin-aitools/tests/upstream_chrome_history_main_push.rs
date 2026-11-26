//! Unmodified upstream `chrome-history` v2.2.0 answering main search through
//! `onMainPush` (`SPEC-015-R8`). The plugin opens Chrome's `History` and `Favicons`
//! SQLite files with its bundled `sql.js` WebAssembly, so it exercises the preload
//! tier fallback. `HOME` points at a fixture profile built with the system `sqlite3`,
//! so no real browser data is read; this is the only test in its binary, so the
//! `HOME` change cannot race. Selection is not exercised: it opens a URL.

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

#[test]
fn spec_015_r8_unmodified_upstream_chrome_history_pushes_fixture_history() {
    let corpus = std::env::var_os("AITOOLS_ZTOOLS_PLUGINS_DIR")
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os("HOME").map(|h| Path::new(&h).join("Desktop/ZTools-plugins/plugins"))
        });
    let Some(source) = corpus
        .map(|dir| dir.join("chrome-history"))
        .filter(|dir| dir.join("plugin.json").is_file())
    else {
        eprintln!("upstream chrome-history corpus absent; skipped");
        return;
    };

    let dir = TempDir::new().unwrap();
    let home = fs::canonicalize(dir.path()).unwrap().join("home");
    let profile = home.join("Library/Application Support/Google/Chrome/Default");
    fs::create_dir_all(&profile).unwrap();
    let history = sqlite(
        &profile.join("History"),
        "create table urls(id integer primary key, url text, title text, last_visit_time integer);\
         insert into urls(url,title,last_visit_time) values\
         ('https://fixture.invalid/a?x=1','Fixture Alpha',3),\
         ('https://fixture.invalid/a?x=1','Fixture Alpha dup',2),\
         ('https://other.invalid/b','Fixture Beta',1),\
         ('https://unrelated.invalid/','Nope',4);",
    );
    let favicons = sqlite(
        &profile.join("Favicons"),
        "create table favicons(id integer primary key, url text);\
         create table icon_mapping(id integer primary key, page_url text, icon_id integer);\
         insert into favicons(id,url) values (1,'https://fixture.invalid/favicon.ico');\
         insert into icon_mapping(page_url,icon_id) values ('https://fixture.invalid/a',1);",
    );
    if !(history && favicons) {
        eprintln!("sqlite3 unavailable; skipped");
        return;
    }
    // Single test in this binary: no other thread reads HOME concurrently.
    std::env::set_var("HOME", &home);

    let plugin = dir.path().join("chrome-history");
    copy_tree(&source, &plugin);
    let before = tree(&plugin);
    let state = AitoolsState::open(dir.path().join("db"), None, &[]).unwrap();
    let result = state.sessions.sync_plugins_directory(&plugin);
    assert!(result.errors.is_empty(), "{:?}", result.errors);

    let groups = state.sessions.query_main_push("Fixture", "ch-1");
    assert_eq!(groups.len(), 1, "{groups:?}");
    assert_eq!(
        (groups[0].feature_code.as_str(), groups[0].cmd_type),
        ("ch", "over")
    );
    let texts: Vec<_> = groups[0].items.iter().map(|i| i.text.as_str()).collect();
    assert_eq!(
        texts,
        [
            "Fixture Alpha - https://fixture.invalid/a?x=1",
            "Fixture Beta - https://other.invalid/b"
        ],
        "newest first, duplicate URL dropped by the plugin"
    );
    assert_eq!(groups[0].items[0].title, "https://fixture.invalid/a?x=1");
    assert_eq!(
        groups[0].items[0].icon.as_deref(),
        Some("https://fixture.invalid/favicon.ico")
    );
    assert!(
        groups[0].items[1]
            .icon
            .as_deref()
            .is_some_and(|icon| icon.starts_with("aitools-plugin://")),
        "plugin-root icon/browser.png: {:?}",
        groups[0].items[1].icon
    );
    assert!(state
        .sessions
        .query_main_push("zzzz-no-visit", "ch-2")
        .is_empty());
    assert_eq!(before, tree(&plugin), "INV-ZTOOLS-IMMUTABLE");
}
