//! Bounded host transport for QuickJS fetch calls which need live JS timers.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::sync::Arc;
use std::thread;

use rquickjs::{Ctx, Function};
use serde_json::json;

use crate::rust_node_compat::{handle_host_bridge_op, PreloadCapabilities};
use crate::{HostBridgeHandler, JsBridgeError, Result};

const MAX_REPLIES_PER_PRELOAD: usize = 4;
const MAX_ACTIVE_HOST_CALLS: usize = 16;
static ACTIVE_HOST_CALLS: AtomicUsize = AtomicUsize::new(0);
static FETCH_TRACE_SEQ: AtomicU64 = AtomicU64::new(0);

struct WorkerSlot;

impl WorkerSlot {
    fn try_acquire() -> Option<Self> {
        let mut active = ACTIVE_HOST_CALLS.load(Ordering::Acquire);
        loop {
            if active >= MAX_ACTIVE_HOST_CALLS {
                return None;
            }
            match ACTIVE_HOST_CALLS.compare_exchange_weak(
                active,
                active + 1,
                Ordering::AcqRel,
                Ordering::Acquire,
            ) {
                Ok(_) => return Some(Self),
                Err(actual) => active = actual,
            }
        }
    }
}

impl Drop for WorkerSlot {
    fn drop(&mut self) {
        ACTIVE_HOST_CALLS.fetch_sub(1, Ordering::Release);
    }
}

struct FetchTasks {
    plugin_id: Arc<str>,
    capabilities: PreloadCapabilities,
    handler: Arc<dyn HostBridgeHandler>,
    waiting: HashMap<u32, Receiver<String>>,
    next_id: u32,
}

impl FetchTasks {
    fn start(&mut self, payload: String) -> String {
        if !self.capabilities.allow_net {
            return json!({"ok": false, "error": "EACCES: network capability disabled", "code": "EACCES"}).to_string();
        }
        if self.waiting.len() >= MAX_REPLIES_PER_PRELOAD {
            return error_reply("too many outstanding fetch replies for this preload");
        }
        let Some(slot) = WorkerSlot::try_acquire() else {
            return error_reply("preload fetch workers are busy");
        };
        let (tx, rx) = mpsc::sync_channel(1);
        let plugin_id = Arc::clone(&self.plugin_id);
        let handler = Arc::clone(&self.handler);
        let capabilities = self.capabilities;
        let trace_seq = FETCH_TRACE_SEQ.fetch_add(1, Ordering::Relaxed);
        let span = tracing::info_span!(
            "preload_abortable_fetch",
            trace_id = %format_args!("preload-fetch-{trace_seq}"),
            plugin_id = %plugin_id,
        );
        // A cancelled JS waiter drops only the receiver; this slot remains owned
        // until the bounded host request finishes. No QuickJS handles leave its thread.
        let worker = thread::Builder::new()
            .name("preload-fetch".into())
            .spawn(move || {
                let _slot = slot;
                let _entered = span.entered();
                let reply = handle_host_bridge_op(
                    "http/request",
                    &payload,
                    &plugin_id,
                    capabilities,
                    &handler,
                );
                let _ = tx.send(reply);
            });
        if worker.is_err() {
            return error_reply("could not schedule preload fetch");
        }
        while self.waiting.contains_key(&self.next_id) {
            self.next_id = self.next_id.wrapping_add(1);
        }
        let id = self.next_id;
        self.next_id = self.next_id.wrapping_add(1);
        self.waiting.insert(id, rx);
        json!({"ok": true, "data": id}).to_string()
    }

    fn poll(&mut self, id: u32) -> String {
        let Some(waiting) = self.waiting.get(&id) else {
            return error_reply("unknown preload fetch request");
        };
        let reply = match waiting.try_recv() {
            Ok(reply) => reply,
            Err(TryRecvError::Empty) => return String::new(),
            Err(TryRecvError::Disconnected) => error_reply("preload fetch worker stopped"),
        };
        self.waiting.remove(&id);
        reply
    }
}

fn error_reply(error: &str) -> String {
    json!({"ok": false, "error": error}).to_string()
}

pub(super) fn install(
    ctx: &Ctx<'_>,
    plugin_id: &str,
    capabilities: PreloadCapabilities,
    handler: Arc<dyn HostBridgeHandler>,
) -> Result<()> {
    let tasks = RefCell::new(FetchTasks {
        plugin_id: plugin_id.into(),
        capabilities,
        handler,
        waiting: HashMap::new(),
        next_id: 0,
    });
    let dispatch = Function::new(ctx.clone(), move |op: String, id: u32, payload: String| {
        let mut tasks = tasks.borrow_mut();
        match op.as_str() {
            "start" => tasks.start(payload),
            "poll" => tasks.poll(id),
            "cancel" => {
                tasks.waiting.remove(&id);
                String::new()
            }
            _ => error_reply("unknown preload fetch operation"),
        }
    })
    .map_err(|err| JsBridgeError::QuickJs(err.to_string()))?;
    ctx.globals()
        .set("__aitools_fetch_task_op", dispatch)
        .map_err(|err| JsBridgeError::QuickJs(err.to_string()))?;
    ctx.eval::<(), _>(include_str!("quickjs_fetch.js"))
        .map_err(|err| JsBridgeError::QuickJs(format!("fetch bootstrap eval error: {err}")))
}
