//! Host-side, per-WebView HTML feature entry queue.

use std::{
    collections::{HashMap, VecDeque},
    sync::{Arc, Mutex, MutexGuard, Weak},
};

use serde_json::Value;
use tauri::{AppHandle, Manager, Runtime, Url, WebviewUrl, WebviewWindow};

use crate::{PluginError, Result};

const MAX_PENDING_ENTRIES: usize = 4;

#[derive(Clone, Default)]
pub(super) struct WindowEntries(Arc<Mutex<HashMap<String, Weak<PluginEntries>>>>);

impl WindowEntries {
    pub(super) fn managed<R: Runtime>(app: &AppHandle<R>) -> Self {
        if app.try_state::<Self>().is_none() {
            // Concurrent callers may both attempt registration; only the first wins.
            app.manage(Self::default());
        }
        app.state::<Self>().inner().clone()
    }

    fn lock(&self) -> Result<MutexGuard<'_, HashMap<String, Weak<PluginEntries>>>> {
        self.0
            .lock()
            .map_err(|_| PluginError::LockPoisoned("plugin window entries"))
    }

    pub(super) fn get(&self, label: &str) -> Result<Option<Arc<PluginEntries>>> {
        Ok(self.lock()?.get(label).and_then(Weak::upgrade))
    }

    pub(super) fn reserve(&self, label: &str, state: &Arc<PluginEntries>) -> Result<()> {
        let mut windows = self.lock()?;
        if windows.get(label).and_then(Weak::upgrade).is_some() {
            return Err(PluginError::HostWindow(
                "Plugin window is still opening".into(),
            ));
        }
        windows.insert(label.to_owned(), Arc::downgrade(state));
        Ok(())
    }

    pub(super) fn retire(&self, label: &str, state: &Arc<PluginEntries>) {
        if let Ok(mut entries) = state.inbox.lock() {
            entries.document = DocumentState::Retired;
            entries.pending.clear();
        }
        if let Ok(mut windows) = self.lock() {
            if windows
                .get(label)
                .is_some_and(|current| current.as_ptr() == Arc::as_ptr(state))
            {
                windows.remove(label);
            }
        }
    }
}

pub(super) struct PluginEntries {
    origin: EntryOrigin,
    inbox: Mutex<Inbox>,
}

pub(super) struct EntryOrigin(String);

impl EntryOrigin {
    fn from_url(url: &Url) -> Option<Self> {
        let host = url.host_str()?;
        Some(Self(match url.port() {
            Some(port) => format!("{}://{host}:{port}", url.scheme()),
            None => format!("{}://{host}", url.scheme()),
        }))
    }

    fn for_webview(url: &WebviewUrl) -> Result<Self> {
        let origin = match url {
            WebviewUrl::CustomProtocol(url) if cfg!(target_os = "windows") => {
                // The builder uses Wry's default HTTP custom-protocol mapping on WebView2.
                // Parse the mapped URL to match the browser's host normalization.
                let mapped =
                    url.as_str()
                        .replacen("aitools-plugin://", "http://aitools-plugin.", 1);
                Url::parse(&mapped).ok().as_ref().and_then(Self::from_url)
            }
            WebviewUrl::CustomProtocol(url) | WebviewUrl::External(url) => Self::from_url(url),
            _ => None,
        };
        origin.ok_or_else(|| PluginError::HostWindow("Plugin entry URL must have an origin".into()))
    }

    /// The serialized origin the host expects the plugin document to report.
    pub(super) fn of(url: &WebviewUrl) -> Result<String> {
        Self::for_webview(url).map(|origin| origin.0)
    }

    fn matches(&self, url: &Url) -> bool {
        Self::from_url(url).is_some_and(|other| other.0 == self.0)
    }
}

#[derive(Default, PartialEq, Eq)]
enum DocumentState {
    #[default]
    Loading,
    Ready,
    Foreign,
    Retired,
}

#[derive(Default)]
struct Inbox {
    document: DocumentState,
    pending: VecDeque<Value>,
}

impl PluginEntries {
    pub(super) fn new(url: &WebviewUrl, initial: Option<Value>) -> Result<Self> {
        let state = Self {
            origin: EntryOrigin::for_webview(url)?,
            inbox: Mutex::new(Inbox::default()),
        };
        if let Some(action) = initial {
            state.enqueue(action)?;
        }
        Ok(state)
    }

    fn lock(&self) -> Result<MutexGuard<'_, Inbox>> {
        self.inbox
            .lock()
            .map_err(|_| PluginError::LockPoisoned("plugin document entries"))
    }

    pub(super) fn enqueue(&self, action: Value) -> Result<()> {
        let mut inbox = self.lock()?;
        if matches!(
            inbox.document,
            DocumentState::Foreign | DocumentState::Retired
        ) {
            return Err(PluginError::HostWindow(
                "Plugin window has no trusted document".into(),
            ));
        }
        if inbox.pending.len() >= MAX_PENDING_ENTRIES {
            return Err(PluginError::HostWindow(
                "Plugin window entry queue is full".into(),
            ));
        }
        inbox.pending.push_back(action);
        Ok(())
    }

    pub(super) fn page_started(&self) {
        if let Ok(mut inbox) = self.lock() {
            if inbox.document != DocumentState::Retired {
                inbox.document = DocumentState::Loading;
            }
        }
    }

    pub(super) fn page_finished(&self, url: &Url) -> usize {
        let Ok(mut inbox) = self.lock() else { return 0 };
        if inbox.document == DocumentState::Retired || url.scheme() == "about" {
            return 0;
        }
        if self.origin.matches(url) {
            inbox.document = DocumentState::Ready;
            return 0;
        }
        inbox.document = DocumentState::Foreign;
        let dropped = inbox.pending.len();
        inbox.pending.clear();
        dropped
    }

    fn take_ready(&self) -> VecDeque<Value> {
        let Ok(mut inbox) = self.lock() else {
            return VecDeque::new();
        };
        if inbox.document == DocumentState::Ready {
            std::mem::take(&mut inbox.pending)
        } else {
            VecDeque::new()
        }
    }

    fn delivery_script(&self) -> Result<Option<String>> {
        let actions = self.take_ready();
        if actions.is_empty() {
            return Ok(None);
        }
        let origin = serde_json::to_string(&self.origin.0)?;
        let payload = serde_json::to_string(&actions)?;
        // The WebView can navigate between the host readiness check and JS execution.
        Ok(Some(format!(
            "(() => {{ if (location.protocol + '//' + location.host !== {origin}) return; \
             for (const action of {payload}) \
             {{ try {{ globalThis.__aitools_dispatch_lifecycle__?.('pluginEnter', action); }} \
             catch {{ console.error('aitools pluginEnter handler failed'); }} }} }})();"
        )))
    }

    pub(super) fn schedule_delivery<R: Runtime>(
        self: &Arc<Self>,
        window: &WebviewWindow<R>,
    ) -> tauri::Result<()> {
        let state = Arc::clone(self);
        let target = window.clone();
        // Drain in the UI queue for both load completion and reuse. No state lock
        // is held when submitting script evaluation to the WebView.
        window.run_on_main_thread(move || {
            let result = state.delivery_script().and_then(|script| {
                if let Some(script) = script {
                    target.eval(script)?;
                }
                Ok(())
            });
            if let Err(error) = result {
                tracing::warn!(plugin_id = target.label(), %error, "failed to deliver plugin entry actions");
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn document() -> Url {
        Url::parse("https://fixture.invalid/index.html").unwrap()
    }

    fn entries(initial: Option<Value>) -> PluginEntries {
        PluginEntries::new(&WebviewUrl::External(document()), initial).unwrap()
    }

    #[test]
    fn spec_015_r7_initial_enter_waits_for_page_and_is_consumed_once() {
        let action = json!({"code": "feature", "type": "text", "payload": "打开"});
        let queue = entries(Some(action.clone()));
        queue.page_started();
        queue.page_finished(&Url::parse("about:blank").unwrap());
        assert!(queue.take_ready().is_empty());
        queue.page_finished(&document());
        assert_eq!(queue.take_ready(), [action]);
        queue.page_finished(&document());
        assert!(queue.take_ready().is_empty());
    }

    #[test]
    fn spec_015_r7c_reused_window_drains_entries_once_in_order() {
        let first = json!({"code": "first", "payload": ["one", "two"]});
        let second = json!({"code": "second", "payload": "三"});
        let next = json!({"code": "third"});
        let queue = entries(Some(first.clone()));
        queue.enqueue(second.clone()).unwrap();
        assert!(queue.delivery_script().unwrap().is_none());
        queue.page_finished(&document());
        let payload = serde_json::to_string(&[first, second]).unwrap();
        let delivery = queue.delivery_script().unwrap().unwrap();
        assert!(delivery.contains(&format!("for (const action of {payload})")));
        assert!(queue.delivery_script().unwrap().is_none());
        queue.enqueue(next.clone()).unwrap();
        assert_eq!(queue.take_ready(), [next]);
    }

    #[test]
    fn spec_015_r7c_bounds_queue_and_retires_old_incarnation() {
        let label = "plugin-fixture";
        let windows = WindowEntries::default();
        let old = Arc::new(entries(Some(json!(0))));
        windows.reserve(label, &old).unwrap();
        for i in 1..MAX_PENDING_ENTRIES {
            windows
                .get(label)
                .unwrap()
                .unwrap()
                .enqueue(json!(i))
                .unwrap();
        }
        assert!(matches!(
            old.enqueue(json!("overflow")),
            Err(PluginError::HostWindow(_))
        ));
        let new = Arc::new(entries(Some(json!("new"))));
        assert!(matches!(
            windows.reserve(label, &new),
            Err(PluginError::HostWindow(_))
        ));
        windows.retire(label, &old);
        windows.reserve(label, &new).unwrap();
        windows.retire(label, &old);
        old.page_finished(&document());
        assert!(old.take_ready().is_empty());
        assert!(old.enqueue(json!("stale")).is_err());
        new.page_finished(&document());
        assert_eq!(
            windows.get(label).unwrap().unwrap().take_ready(),
            [json!("new")]
        );
    }

    #[test]
    fn spec_015_r7c_only_the_configured_origin_can_receive_actions() {
        let queue = entries(Some(json!("private action")));
        assert_eq!(
            queue.page_finished(&Url::parse("https://fixture.invalid:444/").unwrap()),
            1
        );
        assert!(queue.enqueue(json!("wrong origin")).is_err());
        assert!(queue.delivery_script().unwrap().is_none());
        queue.page_started();
        queue.enqueue(json!("trusted action")).unwrap();
        queue.page_finished(&document());
        let script = queue.delivery_script().unwrap().unwrap();
        assert!(script
            .contains("location.protocol + '//' + location.host !== \"https://fixture.invalid\""));
        assert!(!script.contains("private action"));

        let url = crate::plugin_window::parse_plugin_url("a_plugin", "index.html").unwrap();
        let local = PluginEntries::new(&WebviewUrl::CustomProtocol(url.clone()), None).unwrap();
        let served = if cfg!(target_os = "windows") {
            Url::parse("http://aitools-plugin.a_plugin/other.html").unwrap()
        } else {
            url
        };
        assert!(local.origin.matches(&served));
        for other in [
            "aitools-plugin://other/index.html",
            "http://aitools-plugin.a_plugin.invalid/",
            "https://aitools-plugin.a_plugin/",
        ] {
            assert!(!local.origin.matches(&Url::parse(other).unwrap()));
        }
    }
}
