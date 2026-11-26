use std::sync::{mpsc, Arc, Mutex};
use std::time::Duration;

use aitools_js_bridge::{
    HostBridgeHandler, PreloadCapabilities, PreloadExecutionMode, PreloadRuntime,
};
use serde_json::{json, Value};

const PRELOAD: &str = r#"
window.test = {
  async recognize() {
    const controller = new AbortController();
    const timer = setTimeout(() => controller.abort(), 1000);
    try {
      const response = await fetch('http://127.0.0.1:1/ocr', {
        method: 'POST', body: JSON.stringify({ image: 'synthetic' }), signal: controller.signal,
      });
      return await response.json();
    } catch (error) {
      return { error: error.code || error.name };
    } finally {
      clearTimeout(timer);
    }
  },
  async exhaustReplySlots() {
    const controller = new AbortController();
    const waiting = Array.from({ length: 4 }, () =>
      fetch('http://127.0.0.1:1/ocr', { signal: controller.signal }));
    const cancellation = Promise.allSettled(waiting);
    try {
      await fetch('http://127.0.0.1:1/ocr', { signal: controller.signal });
      return 'overload was accepted';
    } catch (error) {
      return error.message;
    } finally {
      controller.abort();
      await cancellation;
    }
  },
  async abortBeforeFetch() {
    const controller = new AbortController();
    controller.abort();
    try {
      await fetch('http://127.0.0.1:1/ocr', { signal: controller.signal });
      return 'did not abort';
    } catch (error) {
      return error.name;
    }
  },
};
"#;

#[derive(Default)]
struct HttpHost {
    calls: Mutex<Vec<Value>>,
    gate: Option<Mutex<mpsc::Receiver<()>>>,
}

impl HostBridgeHandler for HttpHost {
    fn http_op(&self, id: &str, op: &str, payload: Value) -> aitools_js_bridge::Result<Value> {
        assert_eq!(id, "abortable-fetch");
        assert_eq!(op, "http/request");
        self.calls.lock().unwrap().push(payload);
        if let Some(gate) = &self.gate {
            gate.lock()
                .unwrap()
                .recv_timeout(Duration::from_secs(5))
                .ok();
        }
        Ok(json!({"status": 200, "body": "{\"text\":\"local result\"}"}))
    }
}

fn runtime(host: Arc<HttpHost>, caps: PreloadCapabilities) -> (tempfile::TempDir, PreloadRuntime) {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("preload.cjs"), PRELOAD).unwrap();
    let runtime = PreloadRuntime::new(PreloadExecutionMode::PureRustOnly, caps, host);
    runtime
        .load("preload.cjs", "abortable-fetch", dir.path())
        .unwrap();
    (dir, runtime)
}

#[test]
fn spec_015_r2a_preload_fetch_supports_abort_controller_and_host_gate() {
    let host = Arc::new(HttpHost::default());
    let (_dir, allowed) = runtime(host.clone(), PreloadCapabilities::all());
    assert_eq!(
        allowed
            .invoke_window_prop("test.abortBeforeFetch", &[])
            .unwrap(),
        "AbortError"
    );
    assert!(host.calls.lock().unwrap().is_empty());
    assert_eq!(
        allowed.invoke_window_prop("test.recognize", &[]).unwrap(),
        json!({"text": "local result"})
    );
    let (_dir, blocked) = runtime(host.clone(), PreloadCapabilities::restricted());
    assert_eq!(
        blocked.invoke_window_prop("test.recognize", &[]).unwrap(),
        json!({"error": "EACCES"})
    );
    let calls = host.calls.lock().unwrap();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0]["url"], "http://127.0.0.1:1/ocr");
    assert_eq!(calls[0]["method"], "POST");
    assert_eq!(calls[0]["body"], r#"{"image":"synthetic"}"#);
}

#[test]
fn spec_015_r2a_preload_timer_aborts_while_host_request_is_pending() {
    let (release, pending) = mpsc::channel();
    let host = Arc::new(HttpHost {
        gate: Some(Mutex::new(pending)),
        ..Default::default()
    });
    let (_dir, runtime) = runtime(host.clone(), PreloadCapabilities::all());
    let result = runtime.invoke_window_prop("test.recognize", &[]);
    // Release the fake host only after JavaScript has observed cancellation.
    let _ = release.send(());
    assert_eq!(result.unwrap(), json!({"error": "AbortError"}));
    assert_eq!(host.calls.lock().unwrap().len(), 1);
}

#[test]
fn spec_015_r2a_preload_fetch_bounds_outstanding_replies() {
    let (release, pending) = mpsc::channel();
    let host = Arc::new(HttpHost {
        gate: Some(Mutex::new(pending)),
        ..Default::default()
    });
    let (_dir, runtime) = runtime(host.clone(), PreloadCapabilities::all());
    let result = runtime.invoke_window_prop("test.exhaustReplySlots", &[]);
    for _ in 0..4 {
        let _ = release.send(());
    }
    assert_eq!(
        result.unwrap(),
        "too many outstanding fetch replies for this preload"
    );
    let deadline = std::time::Instant::now() + Duration::from_secs(1);
    while host.calls.lock().unwrap().len() < 4 && std::time::Instant::now() < deadline {
        std::thread::yield_now();
    }
    assert_eq!(host.calls.lock().unwrap().len(), 4);
}
