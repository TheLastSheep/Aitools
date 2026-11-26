use std::{
    fs,
    sync::Arc,
    time::{Duration, Instant},
};

use aitools_js_bridge::{PreloadExecutionMode, RecordingListSink};
use serde_json::json;
use tempfile::TempDir;

use crate::{AitoolsState, LaunchResult};

const PLUGIN: &str = "late-list";
const FEATURE: &str = "feed";

/// A list feature that keeps callbacks across dispatches and pushes late from timers.
fn fixture() -> (TempDir, AitoolsState) {
    let dir = TempDir::new().unwrap();
    let root = dir.path().join(PLUGIN);
    fs::create_dir(&root).unwrap();
    fs::write(
        root.join("plugin.json"),
        json!({
            "name": PLUGIN, "version": "1.0.0", "preload": "preload.js",
            "features": [{"code": FEATURE, "cmds": ["feed"]}]
        })
        .to_string(),
    )
    .unwrap();
    fs::write(
        root.join("preload.js"),
        r#"
        const kept = {};
        window.exports = {feed: {mode: 'list', args: {
            enter(action, push) {
                kept.enter = push;
                push([{title: 'entered', payload: 'refresh'}]);
            },
            search(action, query, push) {
                if (query.startsWith('slow')) {
                    setTimeout(() => push([{title: 'late:' + query}]), 120);
                    return [{title: 'pending:' + query}];
                }
                if (query === 'keep') {
                    kept.search = push;
                    return [{title: 'kept'}];
                }
                if (query === 'next') {
                    kept.search([{title: 'stale'}]);
                    return [{title: 'fresh'}];
                }
                push([{title: 'search:' + query, payload: 'refresh'}]);
            },
            select(action, item) {
                kept.enter([{title: 'refreshed'}]);
            }
        }}};
    "#,
    )
    .unwrap();
    let state = AitoolsState::open(dir.path().join("db"), None, &[]).unwrap();
    state
        .sessions
        .set_execution_mode(PreloadExecutionMode::PureRustOnly);
    let result = state.sessions.sync_plugins_directory(&root);
    assert!(result.errors.is_empty(), "{:?}", result.errors);
    (dir, state)
}

fn launch(state: &AitoolsState, sink: &Arc<RecordingListSink>) -> String {
    let LaunchResult::ListMode { session_id, .. } = state
        .sessions
        .launch_item(
            FEATURE,
            PLUGIN,
            "feed",
            Some("plugin"),
            Some("late-push"),
            Some(sink.clone()),
        )
        .unwrap()
    else {
        panic!("expected a list session");
    };
    session_id
}

fn titles(sink: &RecordingListSink) -> Vec<(String, Vec<String>)> {
    sink.events()
        .into_iter()
        .map(|ev| {
            let rows = ev.items.into_iter().map(|item| item.title).collect();
            (ev.trace_id, rows)
        })
        .collect()
}

fn wait_for_late(sink: &RecordingListSink, title: &str) -> Option<String> {
    let deadline = Instant::now() + Duration::from_secs(3);
    while Instant::now() < deadline {
        let hit = titles(sink)
            .into_iter()
            .find(|(_, rows)| rows.iter().any(|row| row == title));
        if let Some((session, _)) = hit {
            return Some(session);
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    None
}

#[test]
fn spec_004_r2b_late_push_reaches_only_its_own_session() {
    let (_dir, state) = fixture();
    let host = &state.sessions;
    let old_sink = Arc::new(RecordingListSink::default());
    let old = launch(&state, &old_sink);

    // The timer fires after `search` returned; the push still streams to its session.
    let res = host
        .search_list_mode(&old, PLUGIN, FEATURE, "slow-1", Some(old_sink.clone()))
        .unwrap();
    assert_eq!(res.items[0].title, "pending:slow-1");
    assert_eq!(wait_for_late(&old_sink, "late:slow-1"), Some(old.clone()));

    // A push scheduled by a retired session must not reach its successor.
    host.search_list_mode(&old, PLUGIN, FEATURE, "slow-2", Some(old_sink.clone()))
        .unwrap();
    assert!(host.dismiss_list_session(PLUGIN, FEATURE, &old).unwrap());
    let new_sink = Arc::new(RecordingListSink::default());
    let new = launch(&state, &new_sink);
    assert_ne!(old, new);
    std::thread::sleep(Duration::from_millis(400));
    let leaked: Vec<_> = titles(&new_sink)
        .into_iter()
        .chain(titles(&old_sink))
        .filter(|(_, rows)| rows.iter().any(|row| row == "late:slow-2"))
        .collect();
    assert!(leaked.is_empty(), "{leaked:?}");
    assert_eq!(titles(&new_sink), [(new.clone(), vec!["entered".into()])]);

    // A superseded search's late push is dropped once a newer search ran.
    host.search_list_mode(&new, PLUGIN, FEATURE, "slow-3", Some(new_sink.clone()))
        .unwrap();
    let res = host
        .search_list_mode(&new, PLUGIN, FEATURE, "now", Some(new_sink.clone()))
        .unwrap();
    assert_eq!(res.items[0].title, "search:now");
    std::thread::sleep(Duration::from_millis(400));
    assert!(titles(&new_sink)
        .iter()
        .all(|(_, rows)| rows.iter().all(|row| row != "late:slow-3")));
    host.dismiss_list_session(PLUGIN, FEATURE, &new).unwrap();
}

#[test]
fn spec_004_r2b_stale_search_push_neither_wins_nor_streams() {
    let (_dir, state) = fixture();
    let host = &state.sessions;
    let sink = Arc::new(RecordingListSink::default());
    let session = launch(&state, &sink);
    host.search_list_mode(&session, PLUGIN, FEATURE, "keep", Some(sink.clone()))
        .unwrap();
    let res = host
        .search_list_mode(&session, PLUGIN, FEATURE, "next", Some(sink.clone()))
        .unwrap();
    assert_eq!(
        res.items
            .iter()
            .map(|i| i.title.as_str())
            .collect::<Vec<_>>(),
        ["fresh"],
        "a callback from an earlier search must not override the current result"
    );
    assert!(titles(&sink)
        .iter()
        .all(|(_, rows)| rows.iter().all(|row| row != "stale")));
    host.dismiss_list_session(PLUGIN, FEATURE, &session)
        .unwrap();
}

#[test]
fn spec_004_r2b_select_refreshes_through_a_kept_callback() {
    let (_dir, state) = fixture();
    let host = &state.sessions;
    let sink = Arc::new(RecordingListSink::default());
    let session = launch(&state, &sink);
    let selected = host
        .select_list_item(
            &session,
            PLUGIN,
            FEATURE,
            json!({"title": "entered", "payload": "refresh"}),
            0,
        )
        .unwrap();
    assert_eq!(selected.out_plugin, Some(false));
    let rows: Vec<_> = selected
        .items
        .unwrap()
        .into_iter()
        .map(|item| item.title)
        .collect();
    assert_eq!(rows, ["refreshed"]);
    assert_eq!(
        titles(&sink).last(),
        Some(&(session.clone(), vec!["refreshed".into()]))
    );
    host.dismiss_list_session(PLUGIN, FEATURE, &session)
        .unwrap();
}
