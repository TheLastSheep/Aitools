//! Main-search `onMainPush` results (`SPEC-015-R8`).
//!
//! Mirrors upstream ZTools: features declaring `mainPush` are matched against the
//! main query, each plugin's `onMainPush` callback is queried with a shared
//! deadline, and selecting a row calls only the registered select callback.

use std::{
    path::Path,
    sync::{mpsc, Arc},
    time::{Duration, Instant},
};

use aitools_core::{current_ztools_platform, to_pinyin_full, to_pinyin_initials, Cmd};
use serde::Serialize;
use serde_json::{json, Value};
use tauri::{Runtime, State, Webview};
use tracing::info_span;

use crate::{ensure_host_webview, session::PluginSessionManager, AitoolsState, PluginError};

const QUERY_DEADLINE: Duration = Duration::from_secs(3);
const MAX_FEATURES: usize = 8;
const MAX_ITEMS: usize = 20;
const MAX_GROUP_BYTES: usize = 256 * 1024;

/// One row returned by a plugin's `onMainPush` callback.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct MainPushItem {
    /// Primary row text (`item.text`).
    pub text: String,
    /// Secondary row text (`item.title`).
    pub title: String,
    /// Icon safe to load in the launcher, if any.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    /// The item exactly as the plugin returned it, passed back on selection.
    pub option: Value,
}

/// Results of one `mainPush` feature for the current query.
#[derive(Debug, Clone, Serialize)]
pub struct MainPushGroup {
    pub plugin_id: String,
    pub plugin_name: String,
    pub feature_code: String,
    pub explain: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    /// Matched cmd type: `text`, `regex` or `over`.
    pub cmd_type: &'static str,
    pub items: Vec<MainPushItem>,
}

#[derive(Debug, Clone)]
struct Candidate {
    plugin_id: String,
    feature_code: String,
    cmd_type: &'static str,
}

fn text_cmd_matches(cmd: &str, query_lower: &str) -> bool {
    let cmd_lower = cmd.to_lowercase();
    if cmd_lower.is_empty() {
        return false;
    }
    cmd_lower.contains(query_lower)
        || query_lower.contains(&cmd_lower)
        || to_pinyin_full(cmd).to_lowercase().contains(query_lower)
        || to_pinyin_initials(cmd).to_lowercase().contains(query_lower)
}

/// Text cmds win (upstream checks them inline); otherwise the shared index decides regex/over.
fn match_cmd_type(cmds: &[Cmd], query_lower: &str, indexed: Option<&str>) -> Option<&'static str> {
    let text = cmds
        .iter()
        .any(|cmd| matches!(cmd, Cmd::Text(alias) if text_cmd_matches(alias, query_lower)));
    if text {
        return Some("text");
    }
    match indexed {
        Some("regex") => Some("regex"),
        Some("over") => Some("over"),
        _ => None,
    }
}

fn is_remote_icon(icon: &str) -> bool {
    let lower = icon.trim_start().to_ascii_lowercase();
    lower.starts_with("https://") || lower.starts_with("http://") || lower.starts_with("data:")
}

/// Keeps remote icons and existing files inside `root`; drops `file:` URLs and escapes.
fn resolve_icon(
    icon: &str,
    root: &Path,
    register: &mut impl FnMut(&Path) -> Option<String>,
) -> Option<String> {
    if is_remote_icon(icon) {
        return Some(icon.to_owned());
    }
    if icon.is_empty() || icon.to_ascii_lowercase().starts_with("file:") {
        return None;
    }
    let root = std::fs::canonicalize(root).ok()?;
    let candidate = std::fs::canonicalize(root.join(icon)).ok()?;
    (candidate.starts_with(&root) && candidate.is_file())
        .then(|| register(&candidate))
        .flatten()
}

fn string_field(item: &Value, key: &str) -> String {
    match item.get(key) {
        Some(Value::String(text)) => text.clone(),
        Some(Value::Number(number)) => number.to_string(),
        _ => String::new(),
    }
}

/// Accepts an array or `{ type: "list", data: [] }`; bounds items and bytes.
fn normalize_items(
    value: &Value,
    root: &Path,
    mut register: impl FnMut(&Path) -> Option<String>,
) -> Vec<MainPushItem> {
    let list = match value {
        Value::Array(items) => items,
        Value::Object(map) if map.get("type").and_then(Value::as_str) == Some("list") => {
            match map.get("data") {
                Some(Value::Array(items)) => items,
                _ => return Vec::new(),
            }
        }
        _ => return Vec::new(),
    };
    let mut bytes = 0;
    let mut out = Vec::new();
    for item in list.iter().filter(|item| item.is_object()) {
        if out.len() == MAX_ITEMS {
            break;
        }
        bytes += serde_json::to_vec(item).map_or(usize::MAX, |encoded| encoded.len());
        if bytes > MAX_GROUP_BYTES {
            break;
        }
        let icon = item
            .get("icon")
            .and_then(Value::as_str)
            .and_then(|icon| resolve_icon(icon, root, &mut register));
        out.push(MainPushItem {
            text: string_field(item, "text"),
            title: string_field(item, "title"),
            icon,
            option: item.clone(),
        });
    }
    out
}

/// Waits on per-feature workers until all answer or the shared deadline passes.
fn collect_until<T>(
    rx: &mpsc::Receiver<(usize, T)>,
    count: usize,
    deadline: Instant,
) -> Vec<Option<T>> {
    let mut results: Vec<Option<T>> = (0..count).map(|_| None).collect();
    for _ in 0..count {
        let remaining = deadline.saturating_duration_since(Instant::now());
        match rx.recv_timeout(remaining) {
            Ok((index, value)) => results[index] = Some(value),
            Err(_) => break,
        }
    }
    results
}

impl PluginSessionManager {
    fn main_push_candidates(&self, query: &str) -> Vec<Candidate> {
        let query_lower = query.to_lowercase();
        let indexed: Vec<(String, String, &'static str)> = self
            .search_index
            .read()
            .ok()
            .and_then(|index| index.search_checked(query).ok())
            .unwrap_or_default()
            .into_iter()
            .map(|hit| (hit.plugin_id, hit.feature_code, hit.match_type))
            .collect();
        let indexed_type = |plugin_id: &str, code: &str| {
            indexed
                .iter()
                .find(|(p, c, _)| p == plugin_id && c == code)
                .map(|(_, _, kind)| *kind)
        };
        let mut out = Vec::new();
        let platform = current_ztools_platform();
        let (disabled, sources) = match self.plugin_enablement.lock() {
            Ok(state) => (
                state
                    .disabled
                    .difference(&state.builtin)
                    .cloned()
                    .collect::<std::collections::HashSet<_>>(),
                state.sources.clone(),
            ),
            Err(_) => return out,
        };
        let dynamic = self.dynamic_features.read().ok();
        let Ok(plugins) = self.loaded_plugins.read() else {
            return out;
        };
        let mut ids: Vec<&String> = plugins.keys().collect();
        ids.sort();
        for id in ids {
            if disabled.contains(id)
                || sources
                    .get(id)
                    .is_none_or(|stamp| !stamp.metadata_matches())
            {
                continue;
            }
            let plugin = &plugins[id];
            let mut features: Vec<(String, Vec<Cmd>)> = plugin
                .to_feature_entries_for_platform(Some(platform))
                .into_iter()
                .filter(|entry| entry.main_push)
                .map(|entry| (entry.code, entry.cmds))
                .collect();
            if let Some(extra) = dynamic.as_ref().and_then(|map| map.get(id)) {
                features.extend(
                    extra
                        .iter()
                        .filter(|feature| feature.main_push)
                        .map(|feature| (feature.code.clone(), feature.cmds.clone())),
                );
            }
            for (code, cmds) in features {
                if out.len() == MAX_FEATURES {
                    return out;
                }
                let known = out
                    .iter()
                    .any(|c: &Candidate| c.plugin_id == plugin.id && c.feature_code == code);
                if known {
                    continue;
                }
                if let Some(cmd_type) =
                    match_cmd_type(&cmds, &query_lower, indexed_type(&plugin.id, &code))
                {
                    out.push(Candidate {
                        plugin_id: plugin.id.clone(),
                        feature_code: code,
                        cmd_type,
                    });
                }
            }
        }
        out
    }

    /// Preload-registered callbacks answer first (R8); otherwise the plugin page (R8a).
    fn main_push_value(
        &self,
        candidate: &Candidate,
        action: &Value,
        deadline: Instant,
    ) -> Option<Value> {
        let preload = self.get_or_load_preload_session(&candidate.plugin_id).ok();
        if let Some((runtime, info)) = &preload {
            if info.has_on_main_push {
                return runtime.main_push(&candidate.feature_code, action).ok();
            }
        }
        let props = preload
            .as_ref()
            .map_or(&[][..], |(_, info)| info.exported_props.as_slice());
        self.query_page_main_push(&candidate.plugin_id, action, props, deadline)
    }

    fn arc_self(&self) -> Option<Arc<Self>> {
        self.self_weak.lock().ok().and_then(|weak| weak.upgrade())
    }

    /// Queries matching `mainPush` features for `query` (`SPEC-015-R8`).
    #[must_use]
    pub fn query_main_push(&self, query: &str, trace_id: &str) -> Vec<MainPushGroup> {
        if query.trim().is_empty() {
            return Vec::new();
        }
        let candidates = self.main_push_candidates(query);
        let Some(me) = self.arc_self().filter(|_| !candidates.is_empty()) else {
            return Vec::new();
        };
        let deadline = Instant::now() + QUERY_DEADLINE;
        let (tx, rx) = mpsc::channel();
        for (index, candidate) in candidates.iter().cloned().enumerate() {
            let (me, worker_tx, payload, trace_id) = (
                Arc::clone(&me),
                tx.clone(),
                query.to_owned(),
                trace_id.to_owned(),
            );
            let worker = move || {
                let _span =
                    info_span!("main_push", %trace_id, plugin_id = %candidate.plugin_id).entered();
                let items = (|| {
                    let _permit = me.plugin_enablement.enter(&candidate.plugin_id).ok()?;
                    if !me.source_current(&candidate.plugin_id) {
                        return None;
                    }
                    let action = json!({
                        "code": candidate.feature_code,
                        "type": candidate.cmd_type,
                        "payload": payload,
                    });
                    let value = me.main_push_value(&candidate, &action, deadline)?;
                    if !me.source_current(&candidate.plugin_id) {
                        return None;
                    }
                    let root = me.loaded_plugin(&candidate.plugin_id)?.root_dir;
                    Some(normalize_items(&value, &root, |path| {
                        me.mounts.register_icon(path)
                    }))
                })();
                let _ = worker_tx.send((index, items.unwrap_or_default()));
            };
            if std::thread::Builder::new()
                .name("main-push".into())
                .spawn(worker)
                .is_err()
            {
                let _ = tx.send((index, Vec::new()));
            }
        }
        drop(tx);
        let results = collect_until(&rx, candidates.len(), deadline);
        let accepted: Vec<_> = candidates
            .into_iter()
            .zip(results)
            .filter_map(|(candidate, items)| {
                let items = items.filter(|items| !items.is_empty())?;
                let permit = self.plugin_enablement.enter(&candidate.plugin_id).ok()?;
                if !self.source_current(&candidate.plugin_id) {
                    return None;
                }
                Some((candidate, items, permit))
            })
            .collect();
        let index = self.search_index.read().ok();
        let groups = accepted
            .iter()
            .map(|(candidate, items, _permit)| {
                let meta = index
                    .as_ref()
                    .and_then(|i| i.feature_meta(&candidate.plugin_id, &candidate.feature_code));
                MainPushGroup {
                    plugin_name: meta
                        .as_ref()
                        .map(|m| m.plugin_name.clone())
                        .unwrap_or_default(),
                    explain: meta.as_ref().map(|m| m.explain.clone()).unwrap_or_default(),
                    icon: meta.and_then(|m| m.icon),
                    plugin_id: candidate.plugin_id.clone(),
                    feature_code: candidate.feature_code.clone(),
                    cmd_type: candidate.cmd_type,
                    items: items.clone(),
                }
            })
            .collect();
        drop(index);
        drop(accepted);
        groups
    }

    /// Calls only the select callback; `Ok(true)` means the launcher should enter the feature.
    ///
    /// # Errors
    ///
    /// Returns [`PluginError::InvalidInput`] unless `feature_code` is a `mainPush` feature of
    /// `plugin_id` and `cmd_type` is `text`, `regex` or `over`.
    pub fn select_main_push(
        &self,
        plugin_id: &str,
        feature_code: &str,
        cmd_type: &str,
        query: &str,
        option: Value,
    ) -> crate::Result<bool> {
        if !matches!(cmd_type, "text" | "regex" | "over") {
            return Err(PluginError::InvalidInput(format!(
                "unknown cmd type '{cmd_type}'"
            )));
        }
        if !self.source_current(plugin_id) {
            return Err(PluginError::InvalidInput(
                "plugin source is unavailable".into(),
            ));
        }
        let declared = self.loaded_plugin(plugin_id).is_some_and(|plugin| {
            plugin
                .to_feature_entries_for_platform(Some(current_ztools_platform()))
                .iter()
                .any(|entry| entry.main_push && entry.code == feature_code)
        }) || self.dynamic_features.read().is_ok_and(|map| {
            map.get(plugin_id).is_some_and(|features| {
                features
                    .iter()
                    .any(|f| f.main_push && f.code == feature_code)
            })
        });
        if !declared {
            return Err(PluginError::InvalidInput(format!(
                "'{plugin_id}/{feature_code}' is not a mainPush feature"
            )));
        }
        let Some(me) = self.arc_self() else {
            return Ok(false);
        };
        let data =
            json!({ "code": feature_code, "type": cmd_type, "payload": query, "option": option });
        let plugin = plugin_id.to_owned();
        let (tx, rx) = mpsc::channel();
        let worker = move || {
            let Ok(_permit) = me.plugin_enablement.enter(&plugin) else {
                let _ = tx.send((0, false));
                return;
            };
            if !me.source_current(&plugin) {
                let _ = tx.send((0, false));
                return;
            }
            let enter = match me.get_or_load_preload_session(&plugin) {
                Ok((runtime, info)) if info.has_on_main_push => runtime
                    .main_push_select(&data)
                    .is_ok_and(|value| value == Value::Bool(true)),
                _ => me.select_page_main_push(&plugin, &data),
            };
            let _ = tx.send((0, enter && me.source_current(&plugin)));
        };
        std::thread::Builder::new()
            .name("main-push-select".into())
            .spawn(worker)?;
        let deadline = Instant::now() + QUERY_DEADLINE;
        Ok(collect_until(&rx, 1, deadline)
            .pop()
            .flatten()
            .unwrap_or(false))
    }
}

#[tauri::command]
pub(crate) async fn query_main_push<R: Runtime>(
    query: String,
    trace_id: Option<String>,
    webview: Webview<R>,
    state: State<'_, AitoolsState>,
) -> Result<Vec<MainPushGroup>, String> {
    ensure_host_webview(webview.label())?;
    let sessions = Arc::clone(&state.sessions);
    let trace_id = trace_id.unwrap_or_else(|| "main-push-0".to_owned());
    tauri::async_runtime::spawn_blocking(move || sessions.query_main_push(&query, &trace_id))
        .await
        .map_err(|err| format!("main push task failed: {err}"))
}

#[tauri::command]
#[expect(
    clippy::too_many_arguments,
    reason = "Tauri IPC command parameters map directly to flat JSON invoke keys"
)]
pub(crate) async fn select_main_push<R: Runtime>(
    plugin_id: String,
    feature_code: String,
    cmd_type: String,
    query: String,
    option: Value,
    trace_id: Option<String>,
    webview: Webview<R>,
    state: State<'_, AitoolsState>,
) -> Result<bool, String> {
    ensure_host_webview(webview.label())?;
    let sessions = Arc::clone(&state.sessions);
    tauri::async_runtime::spawn_blocking(move || {
        let trace = trace_id.unwrap_or_else(|| "main-push-0".to_owned());
        let _span =
            info_span!("main_push_select", trace_id = %trace, plugin_id = %plugin_id).entered();
        sessions
            .select_main_push(&plugin_id, &feature_code, &cmd_type, &query, option)
            .map_err(|err| err.to_string())
    })
    .await
    .map_err(|err| format!("main push select failed: {err}"))?
}

#[cfg(test)]
#[path = "main_push_tests.rs"]
mod tests;
