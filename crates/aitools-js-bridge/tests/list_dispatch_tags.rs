//! `SPEC-004-R2b`: both preload tiers tag every `callbackSetList` push with the
//! dispatch that created the callback, including pushes that land after it returned.

use std::{
    fs,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use aitools_js_bridge::{
    resolve_node_binary, HostBridgeHandler, ListCall, ListItem, NodePreloadRuntime,
    PreloadCapabilities, PreloadExecutionMode, PreloadRuntime,
};
use serde_json::json;
use tempfile::TempDir;

const PRELOAD: &str = r#"
let kept = null;
window.exports = { feed: { mode: 'list', args: {
  enter(action, push) { kept = push; push([{ title: 'entered' }]); },
  search(action, query, push) {
    setTimeout(() => push([{ title: 'late:' + query }]), 60);
    return [{ title: 'pending' }];
  },
  select(action, item) { kept([{ title: 'via-kept' }]); },
} } };
"#;

#[derive(Default)]
struct Recorder(Mutex<Vec<(Option<String>, String)>>);

impl HostBridgeHandler for Recorder {
    fn callback_set_list_for(
        &self,
        _plugin_id: &str,
        dispatch: Option<&str>,
        items: Vec<ListItem>,
    ) -> aitools_js_bridge::Result<()> {
        let title = items.first().map(|i| i.title.clone()).unwrap_or_default();
        self.0
            .lock()
            .unwrap()
            .push((dispatch.map(str::to_owned), title));
        Ok(())
    }
}

impl Recorder {
    fn wait_for(&self, title: &str) -> Option<Option<String>> {
        let deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < deadline {
            let found = self
                .0
                .lock()
                .unwrap()
                .iter()
                .find(|(_, t)| t == title)
                .cloned();
            if let Some((tag, _)) = found {
                return Some(tag);
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        None
    }
}

fn plugin_dir() -> TempDir {
    let dir = TempDir::new().unwrap();
    fs::write(dir.path().join("preload.js"), PRELOAD).unwrap();
    dir
}

type Call<'a> = dyn Fn(ListCall<'_>, &str) -> aitools_js_bridge::Result<serde_json::Value> + 'a;

fn exercise(rec: &Recorder, call: &Call<'_>) {
    let item = json!({ "title": "entered" });
    call(ListCall::Enter, "s#1").unwrap();
    assert_eq!(rec.wait_for("entered"), Some(Some("s#1".into())));
    call(ListCall::Search("q"), "s#2").unwrap();
    assert_eq!(
        rec.wait_for("late:q"),
        Some(Some("s#2".into())),
        "a late timer push keeps the tag of the search that scheduled it"
    );
    call(ListCall::Select(&item), "s#3").unwrap();
    assert_eq!(
        rec.wait_for("via-kept"),
        Some(Some("s#1".into())),
        "a kept callback reports the dispatch that created it"
    );
}

#[test]
fn spec_004_r2b_quickjs_tier_tags_pushes_with_their_dispatch() {
    let dir = plugin_dir();
    let rec = Arc::new(Recorder::default());
    let rt = PreloadRuntime::new(
        PreloadExecutionMode::PureRustOnly,
        PreloadCapabilities::all(),
        Arc::clone(&rec) as Arc<dyn HostBridgeHandler>,
    );
    rt.load("preload.js", "tagged", dir.path()).unwrap();
    let action = json!({ "code": "feed" });
    exercise(&rec, &|call, tag| rt.list_call(call, "feed", &action, tag));
    rt.shutdown().unwrap();
}

#[test]
fn spec_004_r2b_node_tier_tags_pushes_with_their_dispatch() {
    if resolve_node_binary().is_err() {
        eprintln!("node binary absent; skipped");
        return;
    }
    let dir = plugin_dir();
    let rec = Arc::new(Recorder::default());
    let rt = NodePreloadRuntime::new(Arc::clone(&rec) as Arc<dyn HostBridgeHandler>);
    rt.load("preload.js", "tagged", dir.path()).unwrap();
    let action = json!({ "code": "feed" });
    exercise(&rec, &|call, tag| rt.list_call(call, "feed", &action, tag));
    rt.shutdown().unwrap();
}
