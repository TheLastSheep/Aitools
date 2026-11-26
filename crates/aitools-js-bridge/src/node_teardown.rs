//! Bounded teardown of a Node preload child (`SPEC-015-R2c`).
//!
//! Kept apart from the request/reply plumbing in `node_runtime.rs`: it only reads
//! `ActiveChild` state and must stay safe to run from any thread, including the
//! child's own stdout reader.

use std::{
    sync::{atomic::Ordering, Mutex},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use serde_json::json;
use tracing::warn;

use super::{request_on_child, ActiveChild, READER_JOIN_TIMEOUT, SHUTDOWN_GRACE_TIMEOUT};

pub(super) fn terminate_active_child(child_arc: &ActiveChild) {
    let on_reader = thread::current().id() == child_arc.reader_thread;
    // Not behind `call_lock`: the runner answers requests concurrently, so detach hooks still run
    // while another call is outstanding, and that call is released when the child exits.
    if child_arc.alive.load(Ordering::Acquire) && !on_reader {
        let _ = request_on_child(child_arc, "shutdown", json!({}), SHUTDOWN_GRACE_TIMEOUT);
    }
    child_arc.alive.store(false, Ordering::Release);

    if let Ok(mut stdin_guard) = child_arc.stdin.lock() {
        drop(stdin_guard.take());
    }

    if let Ok(mut proc_guard) = child_arc.child.lock() {
        let deadline = Instant::now() + SHUTDOWN_GRACE_TIMEOUT;
        let mut exited = false;
        while Instant::now() < deadline {
            match proc_guard.try_wait() {
                Ok(Some(_)) => {
                    exited = true;
                    break;
                }
                Ok(None) => thread::sleep(Duration::from_millis(20)),
                Err(_) => break,
            }
        }
        if !exited {
            let _ = proc_guard.kill();
            let _ = proc_guard.wait();
        }
    }

    let deadline = Instant::now() + READER_JOIN_TIMEOUT;
    join_reader(
        &child_arc.stdout_thread,
        deadline,
        &child_arc.plugin_id,
        "stdout",
    );
    join_reader(
        &child_arc.stderr_thread,
        deadline,
        &child_arc.plugin_id,
        "stderr",
    );
}

/// Joins a pipe reader unless it is the current thread or still running at `deadline`.
///
/// A descendant of the preload that inherited the pipe keeps it open after the child exits;
/// such a reader is detached and ends on its own when the descendant does (`SPEC-015-R2c`).
fn join_reader(
    slot: &Mutex<Option<JoinHandle<()>>>,
    deadline: Instant,
    plugin_id: &str,
    stream: &str,
) {
    let Some(handle) = slot.lock().ok().and_then(|mut guard| guard.take()) else {
        return;
    };
    if handle.thread().id() == thread::current().id() {
        return;
    }
    while !handle.is_finished() {
        if Instant::now() >= deadline {
            warn!(
                plugin_id = %plugin_id,
                stream,
                "node preload {stream} pipe still open after teardown (held by a descendant process); detaching its reader"
            );
            return;
        }
        thread::sleep(Duration::from_millis(10));
    }
    let _ = handle.join();
}
