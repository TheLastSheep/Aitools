use std::{
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, OnceLock, Weak},
    time::{Duration, Instant},
};

use aitools_js_bridge::PreloadExecutionMode;
use serde_json::{json, Value};
use tempfile::TempDir;

use super::{dispatch_script, PAGE_IDLE_TTL};
use crate::{
    plugin_window::local_page_origin,
    session::{HostWindowController, NoopWindowController, PluginSessionManager, PluginWindowSpec},
    AitoolsState,
};

type Responder = Arc<dyn Fn(&Value) -> Option<Value> + Send + Sync>;

/// Stands in for the Tauri host: plugin pages "register" after opening and answer
/// dispatched calls through the same sync op the real page uses.
struct FakeHost {
    inner: NoopWindowController,
    manager: OnceLock<Weak<PluginSessionManager>>,
    windows: Mutex<HashSet<String>>,
    hidden_opens: Mutex<Vec<(String, String)>>,
    calls: Mutex<Vec<Value>>,
    closed: Mutex<Vec<String>>,
    responder: Mutex<Responder>,
}

impl FakeHost {
    fn new(responder: Responder) -> Arc<Self> {
        Arc::new(Self {
            inner: NoopWindowController::default(),
            manager: OnceLock::new(),
            windows: Mutex::default(),
            hidden_opens: Mutex::default(),
            calls: Mutex::default(),
            closed: Mutex::default(),
            responder: Mutex::new(responder),
        })
    }

    fn manager(&self) -> Arc<PluginSessionManager> {
        self.manager.get().and_then(Weak::upgrade).unwrap()
    }
}

fn parse_call(script: &str) -> Value {
    let start = script.find("const call = ").unwrap() + "const call = ".len();
    let end = start + script[start..].find(";\n").unwrap();
    serde_json::from_str(&script[start..end]).unwrap()
}

impl HostWindowController for FakeHost {
    fn open_plugin_window(&self, spec: PluginWindowSpec<'_>) -> crate::Result<String> {
        self.windows
            .lock()
            .unwrap()
            .insert(spec.plugin_id.to_owned());
        self.inner.open_plugin_window(spec)
    }
    fn close_plugin_window(&self, plugin_id: &str) -> crate::Result<()> {
        self.windows.lock().unwrap().remove(plugin_id);
        self.closed.lock().unwrap().push(plugin_id.to_owned());
        Ok(())
    }
    fn hide_main_window(&self) -> crate::Result<()> {
        Ok(())
    }
    fn show_main_window(&self) -> crate::Result<()> {
        Ok(())
    }
    fn set_expand_height(&self, _height: f64) -> crate::Result<()> {
        Ok(())
    }
    fn emit_event(&self, _event: &str, _payload: Value) {}
    fn eval_plugin_lifecycle(&self, _: &str, _: &str, _: Value, _: Value) {}
    fn has_plugin_window(&self, plugin_id: &str) -> bool {
        self.windows.lock().unwrap().contains(plugin_id)
    }
    fn open_hidden_plugin_window(&self, spec: PluginWindowSpec<'_>) -> crate::Result<()> {
        let id = spec.plugin_id.to_owned();
        self.windows.lock().unwrap().insert(id.clone());
        self.hidden_opens
            .lock()
            .unwrap()
            .push((id.clone(), spec.entry_path.to_owned()));
        let manager = self.manager();
        // The page registers after the host returns, as a real document does.
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(30));
            let flags = json!({"hasCallback": true, "hasSelect": true});
            manager.handle_page_main_push_op(&id, "features/registerMainPush", &flags);
        });
        Ok(())
    }
    fn eval_plugin_script(&self, plugin_id: &str, script: &str) -> bool {
        if !self.has_plugin_window(plugin_id) {
            return false;
        }
        let call = parse_call(script);
        self.calls.lock().unwrap().push(call.clone());
        let responder = Arc::clone(&self.responder.lock().unwrap());
        if let Some(value) = responder(&call) {
            let reply = json!({"callId": call["callId"], "ok": true, "value": value});
            self.manager()
                .handle_page_main_push_op(plugin_id, "features/mainPushResult", &reply);
        }
        true
    }
    fn show_notification(&self, title: &str, body: &str, code: Option<&str>) -> crate::Result<()> {
        self.inner.show_notification(title, body, code)
    }
    fn open_external(&self, url: &str) -> crate::Result<()> {
        self.inner.open_external(url)
    }
    fn open_path(&self, path: &str) -> crate::Result<()> {
        self.inner.open_path(path)
    }
    fn show_item_in_folder(&self, path: &str) -> crate::Result<()> {
        self.inner.show_item_in_folder(path)
    }
    fn beep(&self) {}
    fn show_open_dialog(&self, options: &Value) -> crate::Result<Option<Vec<String>>> {
        self.inner.show_open_dialog(options)
    }
    fn show_save_dialog(&self, options: &Value) -> crate::Result<Option<String>> {
        self.inner.show_save_dialog(options)
    }
}

fn page_plugin(dir: &Path, main: &str) -> PathBuf {
    let plugin = dir.join("pagey");
    fs::create_dir_all(plugin.join("res")).unwrap();
    fs::write(plugin.join("index.html"), "<!doctype html>").unwrap();
    fs::write(plugin.join("res/eq.svg"), "<svg/>").unwrap();
    let manifest = json!({
        "name": "pagey", "pluginName": "Pagey", "version": "1.0.0", "main": main,
        "features": [{"code": "calc", "explain": "Calc", "mainPush": true, "cmds": ["计算"]}]
    });
    fs::write(plugin.join("plugin.json"), manifest.to_string()).unwrap();
    plugin
}

fn load(dir: &Path, plugin: &Path, host: Option<&Arc<FakeHost>>) -> AitoolsState {
    let state = AitoolsState::open(dir.join("db"), None, &[]).unwrap();
    state
        .sessions
        .set_execution_mode(PreloadExecutionMode::PureRustOnly);
    if let Some(host) = host {
        host.manager.set(Arc::downgrade(&state.sessions)).ok();
        state
            .sessions
            .set_window_controller(Arc::clone(host) as Arc<dyn HostWindowController>);
    }
    let result = state.sessions.sync_plugins_directory(plugin);
    assert!(result.errors.is_empty(), "{:?}", result.errors);
    state
}

fn list_answer() -> Responder {
    Arc::new(|call: &Value| {
        let data = &call["data"];
        match call["kind"].as_str() {
            Some("query") => Some(json!({"type": "list", "data": [{
                "text": format!("{}={}", data["code"].as_str()?, data["payload"].as_str()?),
                "icon": "res/eq.svg",
            }]})),
            Some("select") => Some(data["option"]["answer"].clone()),
            _ => None,
        }
    })
}

#[test]
fn spec_015_r8a_page_registered_callback_answers_main_search() {
    let dir = TempDir::new().unwrap();
    let plugin = page_plugin(dir.path(), "index.html");
    let host = FakeHost::new(list_answer());
    let state = load(dir.path(), &plugin, Some(&host));
    let sessions = &state.sessions;

    let groups = sessions.query_main_push("计算", "t-1");
    assert_eq!(groups.len(), 1, "{groups:?}");
    assert_eq!(
        (groups[0].feature_code.as_str(), groups[0].cmd_type),
        ("calc", "text")
    );
    let item = &groups[0].items[0];
    assert_eq!(item.text, "calc=计算");
    assert!(item
        .icon
        .as_deref()
        .is_some_and(|i| i.starts_with("aitools-plugin://")));
    assert_eq!(
        *host.hidden_opens.lock().unwrap(),
        [("pagey".into(), "index.html".into())]
    );
    let first = host.calls.lock().unwrap()[0].clone();
    assert_eq!(first["origin"], json!(local_page_origin("pagey").unwrap()));
    assert_eq!(
        first["data"],
        json!({"code": "calc", "type": "text", "payload": "计算"})
    );

    // A registered page is reused, not reopened.
    assert_eq!(sessions.query_main_push("计算器", "t-2").len(), 1);
    assert_eq!(host.hidden_opens.lock().unwrap().len(), 1);
    assert_eq!(host.calls.lock().unwrap().len(), 2);

    // Replies count only for an outstanding call of the same plugin.
    let pages = &sessions.main_push_pages;
    let (call_id, rx) = pages.begin_call("pagey").unwrap();
    let reply = json!({"callId": call_id, "ok": true, "value": [1]});
    assert!(sessions
        .handle_page_main_push_op("other", "features/mainPushResult", &reply)
        .is_some());
    assert!(rx.try_recv().is_err(), "cross-plugin reply accepted");
    let failed = json!({"callId": call_id, "ok": false, "value": [1]});
    sessions.handle_page_main_push_op("pagey", "features/mainPushResult", &failed);
    assert_eq!(rx.try_recv().unwrap(), Value::Null);
    sessions.handle_page_main_push_op("pagey", "features/mainPushResult", &reply);
    assert!(rx.try_recv().is_err(), "late reply delivered");
    assert!(sessions
        .handle_page_main_push_op("pagey", "db/get", &json!({}))
        .is_none());
}

#[test]
fn spec_015_r8a_select_needs_a_registered_page_and_literal_true() {
    let dir = TempDir::new().unwrap();
    let plugin = page_plugin(dir.path(), "index.html");
    let host = FakeHost::new(list_answer());
    let state = load(dir.path(), &plugin, Some(&host));
    let sessions = &state.sessions;
    let select = |answer: Value| {
        sessions
            .select_main_push("pagey", "calc", "text", "计算", json!({"answer": answer}))
            .unwrap()
    };

    assert!(!select(json!(true)), "selection must not open a page");
    assert!(host.hidden_opens.lock().unwrap().is_empty());
    assert!(host.calls.lock().unwrap().is_empty());

    assert_eq!(sessions.query_main_push("计算", "t-1").len(), 1);
    assert!(select(json!(true)));
    assert!(!select(json!("yes")));
    let calls = host.calls.lock().unwrap();
    assert_eq!(calls[1]["kind"], "select");
    assert_eq!(
        calls[1]["data"],
        json!({"code": "calc", "type": "text", "payload": "计算", "option": {"answer": true}})
    );
}

#[test]
fn spec_015_r8a_hidden_page_retires_when_idle_unless_launched() {
    let dir = TempDir::new().unwrap();
    let plugin = page_plugin(dir.path(), "index.html");
    let host = FakeHost::new(list_answer());
    let state = load(dir.path(), &plugin, Some(&host));
    let sessions = &state.sessions;
    let later = || Instant::now() + PAGE_IDLE_TTL + Duration::from_secs(1);

    assert_eq!(sessions.query_main_push("计算", "t-1").len(), 1);
    assert!(sessions
        .retire_idle_main_push_pages(Instant::now(), PAGE_IDLE_TTL)
        .is_empty());
    assert_eq!(
        sessions.retire_idle_main_push_pages(later(), PAGE_IDLE_TTL),
        ["pagey"]
    );
    assert_eq!(*host.closed.lock().unwrap(), ["pagey"]);
    assert!(!host.has_plugin_window("pagey"));

    // The registration went with the page, so the next query reopens it.
    assert_eq!(sessions.query_main_push("计算", "t-2").len(), 1);
    assert_eq!(host.hidden_opens.lock().unwrap().len(), 2);

    sessions
        .launch_item("calc", "pagey", "计算", None, None, None)
        .unwrap();
    assert!(sessions
        .retire_idle_main_push_pages(later(), PAGE_IDLE_TTL)
        .is_empty());
    assert_eq!(
        host.closed.lock().unwrap().len(),
        1,
        "a launched page stays open"
    );
}

#[test]
fn spec_015_r8a_remote_main_and_headless_host_are_not_queried() {
    let dir = TempDir::new().unwrap();
    let plugin = page_plugin(dir.path(), "https://example.invalid/index.html");
    let host = FakeHost::new(list_answer());
    let state = load(dir.path(), &plugin, Some(&host));
    assert!(state.sessions.query_main_push("计算", "t-1").is_empty());
    assert!(host.hidden_opens.lock().unwrap().is_empty());
    assert!(host.calls.lock().unwrap().is_empty());

    let dir = TempDir::new().unwrap();
    let plugin = page_plugin(dir.path(), "index.html");
    let state = load(dir.path(), &plugin, None);
    let started = Instant::now();
    assert!(state.sessions.query_main_push("计算", "t-2").is_empty());
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "headless host must not wait"
    );
    assert!(!state.sessions.main_push_pages.has_hidden());
}

#[test]
fn spec_015_r8a_page_dispatch_script_runs_against_the_real_shim() {
    let Ok(node) = aitools_js_bridge::resolve_node_binary() else {
        eprintln!("node unavailable; skipped");
        return;
    };
    let origin = local_page_origin("pagey").unwrap();
    let (scheme, host) = origin.split_once("://").unwrap();
    let init = aitools_js_bridge::build_initialization_script("pagey");
    let query = json!({"code": "calc", "type": "text", "payload": "1+1"});
    let scripts = [
        dispatch_script(&origin, "mp-1", "query", &query),
        dispatch_script(
            &origin,
            "mp-2",
            "select",
            &json!({"option": {"answer": true}}),
        ),
        dispatch_script(
            &origin,
            "mp-3",
            "select",
            &json!({"option": {"answer": "yes"}}),
        ),
        dispatch_script("aitools-plugin://other", "mp-4", "query", &query),
    ]
    .join("\n");
    let script = format!(
        r#"
const ops = [];
globalThis.window = globalThis;
globalThis.location = {{ protocol: '{scheme}:', host: '{host}', hostname: '{host}', href: '{origin}/index.html' }};
globalThis.XMLHttpRequest = class {{
  open(method, url) {{ this.url = url; }}
  setRequestHeader() {{}}
  send(body) {{
    ops.push({{ url: this.url, body: JSON.parse(body) }});
    this.status = 200;
    this.responseText = JSON.stringify({{ ok: true, data: true }});
  }}
}};
{init}
ztools.onMainPush(async (a) => ({{ type: 'list', data: [{{ text: a.code + ':' + a.payload }}] }}), (d) => d.option.answer);
{scripts}
setTimeout(() => console.log(JSON.stringify(ops)), 50);
"#
    );
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("page.cjs");
    fs::write(&path, script).unwrap();
    let output = std::process::Command::new(node)
        .arg(&path)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let ops: Vec<Value> = serde_json::from_slice(&output.stdout).unwrap();
    let body = |op: &str| -> Vec<Value> {
        ops.iter()
            .filter(|o| o["url"] == json!(format!("aitools-sync://pagey/features/{op}")))
            .map(|o| o["body"].clone())
            .collect()
    };
    assert_eq!(
        body("registerMainPush"),
        [json!({"hasCallback": true, "hasSelect": true})]
    );
    let reply = |id: &str| {
        body("mainPushResult")
            .into_iter()
            .find(|b| b["callId"] == id)
    };
    assert_eq!(
        reply("mp-1").unwrap()["value"],
        json!({"type": "list", "data": [{"text": "calc:1+1"}]})
    );
    assert_eq!(reply("mp-2").unwrap()["value"], json!(true));
    assert_eq!(reply("mp-3").unwrap()["value"], json!(false));
    assert!(reply("mp-4").is_none(), "foreign-origin call answered");
    assert_eq!(ops.len(), 4, "{ops:?}");
}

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

fn tree(root: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    let mut out = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        for entry in fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                stack.push(path);
            } else {
                out.push((path.clone(), fs::read(&path).unwrap()));
            }
        }
    }
    out.sort();
    out
}

/// Unmodified upstream `calculation-paper` registers `onMainPush` only in its page.
/// This verifies the host routing and call shape; the page itself runs only in a WebView.
#[test]
fn spec_015_r8a_unmodified_calculation_paper_is_queried_through_its_page() {
    let corpus = std::env::var_os("AITOOLS_ZTOOLS_PLUGINS_DIR")
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os("HOME").map(|h| Path::new(&h).join("Desktop/ZTools-plugins/plugins"))
        });
    let Some(source) = corpus
        .map(|dir| dir.join("calculation-paper"))
        .filter(|dir| dir.join("plugin.json").is_file())
    else {
        eprintln!("upstream calculation-paper corpus absent; skipped");
        return;
    };
    let dir = TempDir::new().unwrap();
    let plugin = dir.path().join("calculation-paper");
    copy_tree(&source, &plugin);
    let before = tree(&plugin);
    let host = FakeHost::new(Arc::new(|call: &Value| {
        (call["data"]["code"] == "expression")
            .then(|| json!({"type": "list", "data": [{"icon": "res/equals.svg", "text": "43"}]}))
    }));
    let state = load(dir.path(), &plugin, Some(&host));

    let groups = state.sessions.query_main_push("17 + 26", "upstream-1");
    assert_eq!(groups.len(), 1, "{groups:?}");
    assert_eq!(
        (groups[0].feature_code.as_str(), groups[0].cmd_type),
        ("expression", "regex")
    );
    assert_eq!(groups[0].items[0].text, "43");
    assert!(groups[0].items[0]
        .icon
        .as_deref()
        .is_some_and(|i| i.starts_with("aitools-plugin://")));
    let opens = host.hidden_opens.lock().unwrap().clone();
    assert_eq!(opens, [("calculation-paper".into(), "index.html".into())]);
    assert_eq!(
        host.calls.lock().unwrap()[0]["data"],
        json!({"code": "expression", "type": "regex", "payload": "17 + 26"})
    );
    assert_eq!(before, tree(&plugin));
}
