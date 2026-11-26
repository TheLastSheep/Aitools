//! Main-search `onMainPush` callbacks registered by the plugin page (`SPEC-015-R8a`).
//!
//! Upstream ZTools loads the plugin view before querying it, so callbacks registered
//! by the page (not the preload) still answer main search. The host opens the local
//! page hidden on demand, dispatches an origin-guarded call into it, and accepts the
//! reply only from the same plugin's webview over `aitools-sync://`.

use std::{
    collections::HashMap,
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc, Condvar, Mutex, MutexGuard,
    },
    time::{Duration, Instant},
};

use aitools_core::LoadedPlugin;
use aitools_js_bridge::ExportedWindowProp;
use serde_json::{json, Value};

use crate::session::{PluginSessionManager, PluginWindowSpec};

/// A page opened hidden for main search closes after this long without a query.
pub(crate) const PAGE_IDLE_TTL: Duration = Duration::from_secs(30);
const JANITOR_POLL: Duration = Duration::from_secs(5);
const SELECT_DEADLINE: Duration = Duration::from_secs(3);
const SCRIPT_MARKER: &str = "/*aitools-main-push*/";

/// Runs inside the plugin page with `call = { origin, callId, kind, data }` in scope.
const DISPATCH_BODY: &str = r"if (location.protocol + '//' + location.host !== call.origin) return;
const send = (ok, value) => {
  const sync = globalThis.__aitools_sync_call__;
  if (typeof sync !== 'function') return;
  try { sync('features/mainPushResult', { callId: call.callId, ok, value }); }
  catch (_) { try { sync('features/mainPushResult', { callId: call.callId, ok: false }); } catch (_) {} }
};
const mp = (globalThis.__aitools_lifecycle__ || {}).mainPush || {};
if (call.kind === 'select') {
  let enter = false;
  try { enter = typeof mp.selectCb === 'function' && mp.selectCb(call.data) === true; } catch (_) {}
  send(true, enter);
  return;
}
if (typeof mp.cb !== 'function') { send(false); return; }
Promise.resolve().then(() => mp.cb(call.data)).then(
  (value) => send(true, value === undefined ? [] : value),
  () => send(false));";

#[derive(Debug, Clone, Copy, Default)]
struct Registration {
    query: bool,
    select: bool,
}

#[derive(Default)]
struct Pages {
    registered: HashMap<String, Registration>,
    pending: HashMap<String, (String, mpsc::Sender<Value>)>,
    hidden: HashMap<String, Instant>,
}

/// Page registrations, outstanding calls and hidden pages, per plugin.
#[derive(Default)]
pub(crate) struct MainPushPages {
    state: Mutex<Pages>,
    changed: Condvar,
    seq: AtomicU64,
    janitor: AtomicBool,
}

impl MainPushPages {
    fn lock(&self) -> Option<MutexGuard<'_, Pages>> {
        self.state.lock().ok()
    }

    fn register(&self, plugin_id: &str, payload: &Value) {
        let flag = |key| payload.get(key).and_then(Value::as_bool).unwrap_or(false);
        let registration = Registration {
            query: flag("hasCallback"),
            select: flag("hasSelect"),
        };
        if let Some(mut pages) = self.lock() {
            pages.registered.insert(plugin_id.to_owned(), registration);
        }
        self.changed.notify_all();
    }

    fn registration(&self, plugin_id: &str) -> Registration {
        self.lock()
            .and_then(|pages| pages.registered.get(plugin_id).copied())
            .unwrap_or_default()
    }

    fn forget(&self, plugin_id: &str) {
        if let Some(mut pages) = self.lock() {
            pages.registered.remove(plugin_id);
        }
    }

    fn wait_registered(&self, plugin_id: &str, deadline: Instant) -> bool {
        let Some(mut pages) = self.lock() else {
            return false;
        };
        loop {
            if pages.registered.get(plugin_id).is_some_and(|r| r.query) {
                return true;
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return false;
            }
            pages = match self.changed.wait_timeout(pages, remaining) {
                Ok((guard, _)) => guard,
                Err(_) => return false,
            };
        }
    }

    /// Claims the hidden page for `plugin_id`; `false` when one is already claimed.
    fn claim_hidden(&self, plugin_id: &str) -> bool {
        self.lock().is_some_and(|mut pages| {
            if pages.hidden.contains_key(plugin_id) {
                return false;
            }
            pages.hidden.insert(plugin_id.to_owned(), Instant::now());
            true
        })
    }

    fn touch(&self, plugin_id: &str) {
        if let Some(mut pages) = self.lock() {
            if let Some(used) = pages.hidden.get_mut(plugin_id) {
                *used = Instant::now();
            }
        }
    }

    fn release(&self, plugin_id: &str) {
        if let Some(mut pages) = self.lock() {
            pages.hidden.remove(plugin_id);
        }
    }

    fn has_hidden(&self) -> bool {
        self.lock().is_some_and(|pages| !pages.hidden.is_empty())
    }

    fn begin_call(&self, plugin_id: &str) -> Option<(String, mpsc::Receiver<Value>)> {
        let call_id = format!("mp-{}", self.seq.fetch_add(1, Ordering::Relaxed));
        let (tx, rx) = mpsc::channel();
        self.lock()?
            .pending
            .insert(call_id.clone(), (plugin_id.to_owned(), tx));
        Some((call_id, rx))
    }

    fn end_call(&self, call_id: &str) {
        if let Some(mut pages) = self.lock() {
            pages.pending.remove(call_id);
        }
    }

    /// Delivers a reply only to an outstanding call issued for the same plugin.
    fn accept_reply(&self, plugin_id: &str, payload: &Value) {
        let Some(call_id) = payload.get("callId").and_then(Value::as_str) else {
            return;
        };
        let Some(mut pages) = self.lock() else {
            return;
        };
        if pages
            .pending
            .get(call_id)
            .is_none_or(|(owner, _)| owner != plugin_id)
        {
            return;
        }
        if let Some((_, tx)) = pages.pending.remove(call_id) {
            let value = if payload.get("ok") == Some(&Value::Bool(true)) {
                payload.get("value").cloned().unwrap_or(Value::Null)
            } else {
                Value::Null
            };
            let _ = tx.send(value);
        }
    }

    /// Removes hidden pages unused for `ttl` at `now`, with their registrations.
    fn take_idle(&self, now: Instant, ttl: Duration) -> Vec<String> {
        let Some(mut pages) = self.lock() else {
            return Vec::new();
        };
        let mut idle: Vec<String> = pages
            .hidden
            .iter()
            .filter(|(_, used)| now.saturating_duration_since(**used) >= ttl)
            .map(|(id, _)| id.clone())
            .collect();
        idle.sort();
        for id in &idle {
            pages.hidden.remove(id);
            pages.registered.remove(id);
        }
        idle
    }
}

fn is_remote_entry(entry: &str) -> bool {
    let lower = entry.trim_start().to_ascii_lowercase();
    lower.starts_with("http://") || lower.starts_with("https://")
}

/// The origin-guarded call evaluated in the plugin page.
fn dispatch_script(origin: &str, call_id: &str, kind: &str, data: &Value) -> String {
    let call = json!({ "origin": origin, "callId": call_id, "kind": kind, "data": data });
    format!("{SCRIPT_MARKER}(() => {{ const call = {call};\n{DISPATCH_BODY}\n}})();")
}

impl PluginSessionManager {
    /// Page-only main-push ops from a `plugin-<id>` webview; `None` for any other op.
    pub(crate) fn handle_page_main_push_op(
        &self,
        plugin_id: &str,
        op: &str,
        payload: &Value,
    ) -> Option<Value> {
        match op {
            "features/registerMainPush" => self.main_push_pages.register(plugin_id, payload),
            "features/mainPushResult" => self.main_push_pages.accept_reply(plugin_id, payload),
            _ => return None,
        }
        Some(Value::Bool(true))
    }

    fn local_page(&self, plugin_id: &str) -> Option<(LoadedPlugin, String, String)> {
        let plugin = self.loaded_plugin(plugin_id)?;
        let entry = plugin.main.clone().filter(|main| !is_remote_entry(main))?;
        let origin = crate::plugin_window::local_page_origin(&plugin.id).ok()?;
        Some((plugin, entry, origin))
    }

    /// Queries a page-registered `onMainPush` callback, opening the page hidden if needed.
    pub(crate) fn query_page_main_push(
        &self,
        plugin_id: &str,
        action: &Value,
        exported_props: &[ExportedWindowProp],
        deadline: Instant,
    ) -> Option<Value> {
        let (plugin, entry, origin) = self.local_page(plugin_id)?;
        let pages = &self.main_push_pages;
        let controller = self.window_controller();
        let window_exists = controller.has_plugin_window(plugin_id);
        if !window_exists {
            pages.forget(plugin_id);
        }
        if !pages.registration(plugin_id).query {
            if !window_exists && pages.claim_hidden(plugin_id) {
                let spec = PluginWindowSpec {
                    plugin_id: &plugin.id,
                    entry_path: &entry,
                    title: &plugin.name,
                    width: f64::from(plugin.window_width),
                    height: f64::from(plugin.window_height),
                    exported_props,
                    init_action: None,
                };
                if let Err(error) = controller.open_hidden_plugin_window(spec) {
                    tracing::debug!(plugin_id, %error, "main push page unavailable");
                    pages.release(plugin_id);
                    return None;
                }
                self.spawn_page_janitor();
            }
            if !pages.wait_registered(plugin_id, deadline) {
                return None;
            }
        }
        pages.touch(plugin_id);
        let value = self.call_page(plugin_id, &origin, "query", action, deadline);
        pages.touch(plugin_id);
        value
    }

    /// Calls a page-registered `selectCallback`; never opens a page.
    pub(crate) fn select_page_main_push(&self, plugin_id: &str, data: &Value) -> bool {
        let Some((_, _, origin)) = self.local_page(plugin_id) else {
            return false;
        };
        if !self.window_controller().has_plugin_window(plugin_id) {
            self.main_push_pages.forget(plugin_id);
            return false;
        }
        if !self.main_push_pages.registration(plugin_id).select {
            return false;
        }
        self.main_push_pages.touch(plugin_id);
        let deadline = Instant::now() + SELECT_DEADLINE;
        self.call_page(plugin_id, &origin, "select", data, deadline) == Some(Value::Bool(true))
    }

    fn call_page(
        &self,
        plugin_id: &str,
        origin: &str,
        kind: &str,
        data: &Value,
        deadline: Instant,
    ) -> Option<Value> {
        let (call_id, rx) = self.main_push_pages.begin_call(plugin_id)?;
        let script = dispatch_script(origin, &call_id, kind, data);
        let value = self
            .window_controller()
            .eval_plugin_script(plugin_id, &script)
            .then(|| {
                rx.recv_timeout(deadline.saturating_duration_since(Instant::now()))
                    .ok()
            })
            .flatten();
        self.main_push_pages.end_call(&call_id);
        value
    }

    /// A user launch takes over the page: it is no longer closed when idle.
    pub(crate) fn release_main_push_page(&self, plugin_id: &str) {
        self.main_push_pages.release(plugin_id);
    }

    /// Closes hidden pages unused for `ttl` at `now`; returns the plugins closed.
    pub(crate) fn retire_idle_main_push_pages(&self, now: Instant, ttl: Duration) -> Vec<String> {
        let idle = self.main_push_pages.take_idle(now, ttl);
        let controller = self.window_controller();
        for plugin_id in &idle {
            if let Err(error) = controller.close_plugin_window(plugin_id) {
                tracing::warn!(plugin_id = %plugin_id, %error, "failed to close idle main push page");
            }
        }
        idle
    }

    fn spawn_page_janitor(&self) {
        let pages = &self.main_push_pages;
        if pages
            .janitor
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return;
        }
        let Some(weak) = self.self_weak.lock().ok().map(|weak| weak.clone()) else {
            pages.janitor.store(false, Ordering::Release);
            return;
        };
        let spawned = std::thread::Builder::new()
            .name("main-push-pages".into())
            .spawn(move || loop {
                std::thread::sleep(JANITOR_POLL);
                let Some(manager) = weak.upgrade() else {
                    return;
                };
                manager.retire_idle_main_push_pages(Instant::now(), PAGE_IDLE_TTL);
                let pages = &manager.main_push_pages;
                if pages.has_hidden() {
                    continue;
                }
                pages.janitor.store(false, Ordering::Release);
                // A page claimed after the check above must still be retired.
                let reclaimed = pages.has_hidden()
                    && pages
                        .janitor
                        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
                        .is_ok();
                if !reclaimed {
                    return;
                }
            });
        if spawned.is_err() {
            pages.janitor.store(false, Ordering::Release);
        }
    }
}

#[cfg(test)]
#[path = "main_push_page_tests.rs"]
mod tests;
