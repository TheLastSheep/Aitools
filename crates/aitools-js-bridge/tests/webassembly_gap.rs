//! `SPEC-015-R2b` 1a: QuickJS has no WebAssembly, so reading it is a sticky
//! `NodeCompatGap` even when the plugin catches the error itself (as upstream
//! `chrome-history` does around its bundled `sql.js`).

use std::{fs, sync::Arc};

use aitools_js_bridge::{
    resolve_node_binary, HostBridgeHandler, JsBridgeError, PreloadCapabilities,
    PreloadExecutionMode, PreloadRuntime, PreloadTier,
};
use serde_json::json;
use tempfile::TempDir;

const PRELOAD: &str = r#"
window.ztools.onMainPush(async ({ payload }) => {
  if (payload === 'plain') return [{ text: 'plain:' + Object.keys(window).includes('WebAssembly') }];
  try {
    const memory = new WebAssembly.Memory({ initial: 1 });
    return [{ text: 'wasm:' + memory.buffer.byteLength }];
  } catch (err) {
    return [{ text: 'caught:' + err.message }];
  }
});
"#;

struct Quiet;
impl HostBridgeHandler for Quiet {}

fn runtime(mode: PreloadExecutionMode) -> (TempDir, PreloadRuntime) {
    let dir = TempDir::new().unwrap();
    fs::write(dir.path().join("preload.js"), PRELOAD).unwrap();
    let rt = PreloadRuntime::new(mode, PreloadCapabilities::all(), Arc::new(Quiet));
    rt.load("preload.js", "wasm-user", dir.path()).unwrap();
    (dir, rt)
}

#[test]
fn spec_015_r2b_caught_webassembly_access_still_reports_a_gap() {
    let (_dir, rt) = runtime(PreloadExecutionMode::PureRustOnly);
    let plain = rt
        .main_push("f", &json!({ "type": "over", "payload": "plain" }))
        .unwrap();
    assert_eq!(
        plain,
        json!([{ "text": "plain:false" }]),
        "untouched accessor is invisible"
    );
    match rt.main_push("f", &json!({ "type": "over", "payload": "db" })) {
        Err(JsBridgeError::NodeCompatGap { capability, .. }) => {
            assert_eq!(capability, "WebAssembly");
        }
        other => panic!("caught error must still be a gap: {other:?}"),
    }
    assert_eq!(rt.active_tier(), PreloadTier::QuickJsNodeCompat);
    rt.shutdown().unwrap();
}

#[test]
fn spec_015_r2b_webassembly_gap_promotes_to_node_and_answers() {
    if resolve_node_binary().is_err() {
        eprintln!("node binary absent; skipped");
        return;
    }
    let (_dir, rt) = runtime(PreloadExecutionMode::RustFirstWithFallback);
    let rows = rt
        .main_push("f", &json!({ "type": "over", "payload": "db" }))
        .unwrap();
    assert_eq!(rows, json!([{ "text": "wasm:65536" }]));
    assert_eq!(rt.active_tier(), PreloadTier::SystemNodeFallback);
    rt.shutdown().unwrap();
}

const FETCH_PRELOAD: &str = r#"
const path = require('path');
window.ztools.onMainPush(async ({ payload }) => {
  const attempt = async (target) => {
    try {
      const res = await fetch(target);
      const bytes = new Uint8Array(await res.arrayBuffer());
      return res.headers.get('content-type') + ':' + bytes.length;
    } catch (err) {
      return 'rejected:' + err.message;
    }
  };
  return [
    { text: await attempt(path.join(__dirname, 'lib', 'mod.wasm')) },
    { text: await attempt('lib/mod.wasm') },
    { text: await attempt('file://' + path.join(__dirname, 'notes.txt')) },
    { text: await attempt(path.join(__dirname, '..', 'outside.txt')) },
    { text: await attempt(path.join(__dirname, 'missing.wasm')) },
  ];
});
"#;

#[test]
fn spec_015_r2b_node_fetch_serves_plugin_files_like_the_page() {
    use aitools_js_bridge::NodePreloadRuntime;
    if resolve_node_binary().is_err() {
        eprintln!("node binary absent; skipped");
        return;
    }
    let root = TempDir::new().unwrap();
    let dir = root.path().join("plugin");
    fs::create_dir_all(dir.join("lib")).unwrap();
    fs::write(dir.join("preload.js"), FETCH_PRELOAD).unwrap();
    fs::write(dir.join("lib/mod.wasm"), b"\0asm\x01\0\0\0").unwrap();
    fs::write(dir.join("notes.txt"), b"hello").unwrap();
    fs::write(root.path().join("outside.txt"), b"secret").unwrap();
    let rt = NodePreloadRuntime::new(Arc::new(Quiet));
    rt.load("preload.js", "fetcher", &dir).unwrap();
    let rows = rt
        .main_push("f", &json!({ "type": "over", "payload": "x" }))
        .unwrap();
    let texts: Vec<_> = rows
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["text"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(
        texts,
        [
            "application/wasm:8",
            "application/wasm:8",
            "text/plain:5",
            "rejected:fetch failed",
            "rejected:fetch failed",
        ]
    );
    rt.shutdown().unwrap();
}
