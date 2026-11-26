//! `SPEC-015-R2c`: deterministic `NodePreloadRuntime` teardown.
//!
//! Each scenario runs under a watchdog so a regression shows up as a failed
//! assertion instead of a hung test binary.

use std::{
    fs,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Arc, Mutex, OnceLock, Weak,
    },
    thread,
    time::{Duration, Instant},
};

use aitools_js_bridge::{
    resolve_node_binary, HostBridgeHandler, NodePreloadRuntime, NodeRuntimeConfig, Result,
};
use serde_json::{json, Value};
use tempfile::TempDir;

const PRELOAD: &str = r#"
const { spawn } = require('child_process');
window.exports = {
  kill: {
    mode: 'list',
    args: {
      enter(action, callbackSetList) {
        window.ztools.outPlugin(true);
        callbackSetList([]);
      },
    },
  },
  slow: {
    mode: 'list',
    args: {
      enter() {
        return new Promise((resolve) => setTimeout(() => resolve([]), 10000));
      },
    },
  },
  spawn: {
    mode: 'list',
    args: {
      enter() {
        const child = spawn(process.execPath, ['-e', 'setInterval(() => {}, 1000)'], {
          stdio: ['ignore', 'inherit', 'inherit'],
        });
        return { pid: child.pid };
      },
    },
  },
};
"#;

/// Mirrors the desktop host's `window/outPlugin` handling: with `isKill` it calls
/// `plugin_out(true)` and then `shutdown()` on the runtime that issued the RPC,
/// on the runtime's own stdout reader thread.
#[derive(Default)]
struct KillingHost {
    runtime: OnceLock<Weak<NodePreloadRuntime>>,
    handled: AtomicBool,
    plugin_out: Mutex<Option<String>>,
    took: Mutex<Option<Duration>>,
}

impl HostBridgeHandler for KillingHost {
    fn window_op(&self, _plugin_id: &str, op: &str, payload: Value) -> Result<Value> {
        if op != "window/outPlugin" || payload.get("isKill") != Some(&Value::Bool(true)) {
            return Ok(Value::Bool(true));
        }
        let started = Instant::now();
        if let Some(rt) = self.runtime.get().and_then(Weak::upgrade) {
            let out = rt.plugin_out(true);
            *self.plugin_out.lock().unwrap() = Some(format!("{out:?}"));
            rt.shutdown()?;
        }
        *self.took.lock().unwrap() = Some(started.elapsed());
        self.handled.store(true, Ordering::Release);
        Ok(Value::Bool(true))
    }
}

fn node_available() -> bool {
    if resolve_node_binary().is_err() {
        eprintln!("node binary absent; skipped");
        return false;
    }
    true
}

fn plugin_dir() -> TempDir {
    let dir = TempDir::new().unwrap();
    fs::write(dir.path().join("preload.js"), PRELOAD).unwrap();
    dir
}

fn config(call_timeout: Duration) -> NodeRuntimeConfig {
    NodeRuntimeConfig {
        call_timeout,
        ..NodeRuntimeConfig::default()
    }
}

/// Runs `work` on its own thread and returns its value with the elapsed time, or
/// `None` if it did not finish within `limit` (the thread is left behind).
fn within<T: Send + 'static>(
    limit: Duration,
    work: impl FnOnce() -> T + Send + 'static,
) -> Option<(T, Duration)> {
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let started = Instant::now();
        let value = work();
        let _ = tx.send((value, started.elapsed()));
    });
    rx.recv_timeout(limit).ok()
}

#[test]
fn spec_015_r2c_out_plugin_kill_from_the_preload_tears_down_without_self_join() {
    if !node_available() {
        return;
    }
    let dir = plugin_dir();
    let host = Arc::new(KillingHost::default());
    let rt = Arc::new(NodePreloadRuntime::with_config(
        config(Duration::from_secs(8)),
        Arc::clone(&host) as Arc<dyn HostBridgeHandler>,
    ));
    host.runtime.set(Arc::downgrade(&rt)).unwrap();
    rt.load("preload.js", "killer", dir.path()).unwrap();

    let caller = Arc::clone(&rt);
    let (entered, took) = within(Duration::from_secs(12), move || {
        caller.enter(
            "kill",
            &json!({ "code": "kill", "type": "text", "payload": "kill" }),
        )
    })
    .expect("enter must return once the preload killed itself");

    assert!(
        took < Duration::from_secs(3),
        "enter waited {took:?}: teardown blocked on the in-flight call or the reader thread"
    );
    assert!(
        entered.is_err(),
        "the killed child cannot answer: {entered:?}"
    );
    assert!(
        host.handled.load(Ordering::Acquire),
        "host handler never returned"
    );
    let handler_took = host.took.lock().unwrap().unwrap();
    assert!(
        handler_took < Duration::from_secs(2),
        "host handler took {handler_took:?}"
    );
    let out = host.plugin_out.lock().unwrap().clone().unwrap();
    assert!(
        out.starts_with("Err("),
        "re-entrant plugin_out must fail fast: {out}"
    );
    assert!(!rt.is_alive());
    assert!(rt.plugin_id().is_none());
}

#[test]
fn spec_015_r2c_graceful_shutdown_does_not_wait_for_an_in_flight_call() {
    if !node_available() {
        return;
    }
    let dir = plugin_dir();
    let rt = Arc::new(NodePreloadRuntime::with_config(
        config(Duration::from_secs(20)),
        Arc::new(KillingHost::default()),
    ));
    rt.load("preload.js", "sleeper", dir.path()).unwrap();

    let (tx, rx) = mpsc::channel();
    let caller = Arc::clone(&rt);
    thread::spawn(move || {
        let res = caller.enter("slow", &json!({ "code": "slow", "type": "text" }));
        let _ = tx.send(res);
    });
    thread::sleep(Duration::from_millis(300));

    let stopper = Arc::clone(&rt);
    let (res, took) = within(Duration::from_secs(15), move || stopper.shutdown())
        .expect("shutdown must not hang");
    res.unwrap();
    assert!(
        took < Duration::from_secs(2),
        "shutdown waited {took:?} for the outstanding call instead of the grace period"
    );
    let outstanding = rx
        .recv_timeout(Duration::from_secs(3))
        .expect("the outstanding call must be released by teardown");
    assert!(outstanding.is_err(), "{outstanding:?}");
    assert!(!rt.is_alive());
}

#[cfg(unix)]
fn process_exists(pid: u64) -> bool {
    std::process::Command::new("kill")
        .args(["-0", &pid.to_string()])
        .stderr(std::process::Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

#[cfg(unix)]
fn find_pid(value: &Value) -> Option<u64> {
    match value {
        Value::Object(map) => map
            .get("pid")
            .and_then(Value::as_u64)
            .or_else(|| map.values().find_map(find_pid)),
        Value::Array(items) => items.iter().find_map(find_pid),
        _ => None,
    }
}

#[cfg(unix)]
#[test]
fn spec_015_r2c_shutdown_is_not_held_by_a_descendant_holding_the_protocol_pipe() {
    if !node_available() {
        return;
    }
    let dir = plugin_dir();
    let rt = Arc::new(NodePreloadRuntime::with_config(
        config(Duration::from_secs(8)),
        Arc::new(KillingHost::default()),
    ));
    rt.load("preload.js", "spawner", dir.path()).unwrap();
    let entered = rt
        .enter("spawn", &json!({ "code": "spawn", "type": "text" }))
        .unwrap();
    let pid = find_pid(&entered).unwrap_or_else(|| panic!("no grandchild pid in {entered}"));
    assert!(process_exists(pid), "grandchild {pid} did not start");

    let stopper = Arc::clone(&rt);
    let finished = within(Duration::from_secs(5), move || stopper.shutdown());
    let survived = process_exists(pid);
    if survived {
        let _ = std::process::Command::new("kill")
            .args(["-KILL", &pid.to_string()])
            .status();
    }

    let (res, took) =
        finished.expect("shutdown hung on a reader whose pipe a descendant kept open");
    res.unwrap();
    assert!(took < Duration::from_secs(2), "shutdown took {took:?}");
    assert!(
        survived,
        "descendants are left running, as upstream Electron leaves them when a plugin exits"
    );
    assert!(!rt.is_alive());
}
