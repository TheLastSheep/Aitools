//! Headless list session lifecycle and decoding of ZTools callback results.

use std::sync::{atomic::Ordering, Arc};

use aitools_core::LoadedPlugin;
use aitools_js_bridge::{
    CallbackTable, ListCall, ListItem, ListPushEvent, ListPushSink, PreloadRuntime,
};
use serde_json::{json, Value};

use crate::{
    session::{LaunchResult, ListSearchResponse, PluginSessionManager, SelectListResult},
    PluginError,
};

pub(crate) struct ListModeSession {
    feature_code: String,
    action: Value,
    // None means no callback for this dispatch; Some(empty) clears the list.
    pushed: Option<Vec<ListItem>>,
    // Latest dispatch number and whether it is a `select` (`SPEC-004-R2b`).
    dispatch: u64,
    selecting: bool,
}

fn dispatch_tag(session_id: &str, dispatch: u64) -> String {
    format!("{session_id}#{dispatch}")
}

fn parse_dispatch_tag(tag: &str) -> Option<(&str, u64)> {
    let (session_id, dispatch) = tag.rsplit_once('#')?;
    Some((session_id, dispatch.parse().ok()?))
}

enum ListSinkUpdate {
    Keep,
    Replace(Option<Arc<dyn ListPushSink>>),
}

impl PluginSessionManager {
    /// Records and streams a `callbackSetList` push from the dispatch tagged `dispatch`.
    ///
    /// Pushes from retired sessions, superseded dispatches or untagged callbacks are
    /// dropped (`SPEC-004-R2b`); accepted late pushes still stream to the session sink.
    pub fn handle_callback_set_list_for(
        &self,
        plugin_id: &str,
        dispatch: Option<&str>,
        items: Vec<ListItem>,
    ) {
        let Some((session_id, number)) = dispatch.and_then(parse_dispatch_tag) else {
            return;
        };
        let Some((feature_code, sink)) = (|| {
            let active = self.active_list_session_by_plugin.lock().ok()?;
            if active.get(plugin_id)?.as_str() != session_id {
                return None;
            }
            let mut sessions = self.list_sessions.lock().ok()?;
            let session = sessions.get_mut(session_id)?;
            // A `select` may refresh rows through a callback kept from an earlier dispatch.
            let current =
                number == session.dispatch || (session.selecting && number < session.dispatch);
            if !current {
                return None;
            }
            session
                .pushed
                .get_or_insert_with(Vec::new)
                .clone_from(&items);
            let sinks = self.active_list_sinks.lock().ok()?;
            Some((session.feature_code.clone(), sinks.get(plugin_id).cloned()))
        })() else {
            return;
        };
        if let Some(sink) = sink {
            sink.push_list(ListPushEvent {
                trace_id: session_id.to_owned(),
                plugin_id: plugin_id.to_owned(),
                handle: CallbackTable::new().register(plugin_id, &feature_code, "list"),
                items,
            });
        }
    }

    pub(crate) fn enter_headless(
        &self,
        plugin: &LoadedPlugin,
        runtime: &PreloadRuntime,
        action: Value,
        is_list: bool,
        list_sink: Option<Arc<dyn ListPushSink>>,
    ) -> crate::Result<LaunchResult> {
        let feature_code = action["code"].as_str().unwrap_or_default().to_owned();
        let plugin_id = &plugin.id;
        let session_id = format!(
            "list-{}",
            self.session_seq.fetch_add(1, Ordering::Relaxed) + 1
        );
        {
            let mut active = self
                .active_list_session_by_plugin
                .lock()
                .map_err(|_| PluginError::LockPoisoned("active_list_session_by_plugin"))?;
            let mut sessions = self
                .list_sessions
                .lock()
                .map_err(|_| PluginError::LockPoisoned("list_sessions"))?;
            self.replace_list_sink(plugin_id, list_sink)?;
            if let Some(previous) = active.insert(plugin_id.clone(), session_id.clone()) {
                sessions.remove(&previous);
            }
            sessions.insert(
                session_id.clone(),
                ListModeSession {
                    feature_code: feature_code.clone(),
                    action: action.clone(),
                    pushed: None,
                    dispatch: 1,
                    selecting: false,
                },
            );
        }
        let tag = dispatch_tag(&session_id, 1);
        let result = runtime.list_call(ListCall::Enter, &feature_code, &action, &tag);
        let enter_value = match result {
            Ok(value) => value,
            Err(err) => {
                self.dismiss_list_session(plugin_id, &feature_code, &session_id)?;
                return Err(PluginError::Execution(format!(
                    "preload onPluginEnter failed: {err}"
                )));
            }
        };
        let enter_value = preload_result(enter_value);
        let items = self
            .take_list_push(&session_id)
            .unwrap_or_else(|| extract_list_items_from_value(&enter_value));
        self.record_successful_launch(plugin_id, &feature_code);
        if is_list || !items.is_empty() {
            let plugin_icon = self.resolve_feature_icon_uri(plugin, &feature_code);
            let plugin_icon_is_dark = plugin_icon
                .as_deref()
                .and_then(|uri| self.analyze_plugin_icon_cached(uri));
            return Ok(LaunchResult::ListMode {
                session_id,
                plugin_id: plugin_id.clone(),
                plugin_name: plugin.name.clone(),
                feature_code,
                placeholder: Some(format!("搜索 {}…", plugin.name)),
                items,
                plugin_icon,
                plugin_icon_is_dark,
            });
        }
        self.dismiss_list_session(plugin_id, &feature_code, &session_id)?;
        Ok(LaunchResult::ExecutedHeadless {
            plugin_id: plugin_id.clone(),
            feature_code,
            message: extract_headless_message(&enter_value),
            output: (!enter_value.is_null()).then_some(enter_value),
            hide_main: Some(true),
        })
    }

    // Registration and retirement take locks in the order active -> sessions -> sinks.
    fn replace_list_sink(
        &self,
        plugin_id: &str,
        sink: Option<Arc<dyn ListPushSink>>,
    ) -> crate::Result<()> {
        let mut sinks = self
            .active_list_sinks
            .lock()
            .map_err(|_| PluginError::LockPoisoned("active_list_sinks"))?;
        if let Some(sink) = sink {
            sinks.insert(plugin_id.to_owned(), sink);
        } else {
            sinks.remove(plugin_id);
        }
        Ok(())
    }

    pub(crate) fn dismiss_list_session(
        &self,
        plugin_id: &str,
        feature_code: &str,
        session_id: &str,
    ) -> crate::Result<bool> {
        let mut active = self
            .active_list_session_by_plugin
            .lock()
            .map_err(|_| PluginError::LockPoisoned("active_list_session_by_plugin"))?;
        if active.get(plugin_id).is_none_or(|id| id != session_id) {
            return Ok(false);
        }
        let mut sessions = self
            .list_sessions
            .lock()
            .map_err(|_| PluginError::LockPoisoned("list_sessions"))?;
        if sessions
            .get(session_id)
            .is_none_or(|session| session.feature_code != feature_code)
        {
            return Ok(false);
        }
        self.replace_list_sink(plugin_id, None)?;
        sessions.remove(session_id);
        active.remove(plugin_id);
        Ok(true)
    }

    fn reset_list_results(
        &self,
        plugin_id: &str,
        feature_code: &str,
        session_id: &str,
        search_sink: ListSinkUpdate,
        selecting: bool,
    ) -> crate::Result<(Value, String)> {
        let not_found = || PluginError::NotFound(format!("inactive list session '{session_id}'"));
        let active = self
            .active_list_session_by_plugin
            .lock()
            .map_err(|_| PluginError::LockPoisoned("active_list_session_by_plugin"))?;
        if active.get(plugin_id).is_none_or(|id| id != session_id) {
            return Err(not_found());
        }
        let mut sessions = self
            .list_sessions
            .lock()
            .map_err(|_| PluginError::LockPoisoned("list_sessions"))?;
        let session = sessions
            .get_mut(session_id)
            .filter(|s| s.feature_code == feature_code)
            .ok_or_else(not_found)?;
        if let ListSinkUpdate::Replace(sink) = search_sink {
            self.replace_list_sink(plugin_id, sink)?;
        }
        session.pushed = None;
        session.dispatch += 1;
        session.selecting = selecting;
        Ok((
            session.action.clone(),
            dispatch_tag(session_id, session.dispatch),
        ))
    }

    fn take_list_push(&self, session_id: &str) -> Option<Vec<ListItem>> {
        self.list_sessions
            .lock()
            .ok()?
            .get_mut(session_id)?
            .pushed
            .take()
    }

    /// Queries an active ZTools `mode: "list"` preload session (`SPEC-015-R3`, `SPEC-016-R2`).
    ///
    /// # Errors
    ///
    /// Returns [`PluginError`] if the preload session cannot be found or `search()` fails.
    pub fn search_list_mode(
        &self,
        session_id: &str,
        plugin_id: &str,
        feature_code: &str,
        query: &str,
        list_sink: Option<Arc<dyn ListPushSink>>,
    ) -> crate::Result<ListSearchResponse> {
        let _permit = self.plugin_enablement.enter(plugin_id)?;
        let (action, tag) = self.reset_list_results(
            plugin_id,
            feature_code,
            session_id,
            ListSinkUpdate::Replace(list_sink),
            false,
        )?;
        let (rt, _) = self
            .get_or_load_preload_session(plugin_id)
            .map_err(|e| PluginError::Execution(e.message))?;
        let search_val = rt
            .list_call(ListCall::Search(query), feature_code, &action, &tag)
            .map_err(|e| PluginError::Execution(format!("list search failed: {e}")))?;

        let items = self
            .take_list_push(session_id)
            .unwrap_or_else(|| extract_list_items_from_value(&preload_result(search_val)));
        Ok(ListSearchResponse {
            session_id: session_id.to_string(),
            items,
        })
    }

    /// Dispatches item selection inside an active ZTools `mode: "list"` session (`SPEC-015-R3`, `SPEC-016-R2`).
    ///
    /// # Errors
    ///
    /// Returns [`PluginError`] if the preload session fails to process the selection.
    pub fn select_list_item(
        &self,
        session_id: &str,
        plugin_id: &str,
        feature_code: &str,
        item: Value,
        index: usize,
    ) -> crate::Result<SelectListResult> {
        let _permit = self.plugin_enablement.enter(plugin_id)?;
        let (action, tag) = self.reset_list_results(
            plugin_id,
            feature_code,
            session_id,
            ListSinkUpdate::Keep,
            true,
        )?;
        if let Ok(mut flags) = self.window_flag_hints.lock() {
            flags.insert(plugin_id.to_string(), (false, false));
        }
        let (rt, _) = self
            .get_or_load_preload_session(plugin_id)
            .map_err(|e| PluginError::Execution(e.message))?;
        let mut item_payload = item;
        if let Some(obj) = item_payload.as_object_mut() {
            obj.entry("index".to_string())
                .or_insert_with(|| json!(index));
        }
        let select_val = rt
            .list_call(ListCall::Select(&item_payload), feature_code, &action, &tag)
            .map_err(|e| PluginError::Execution(format!("list select failed: {e}")))?;

        let select_val = preload_result(select_val);
        let (out_flag, hide_flag) = self
            .window_flag_hints
            .lock()
            .ok()
            .and_then(|g| g.get(plugin_id).copied())
            .unwrap_or((false, false));
        let next_items = self.take_list_push(session_id).or_else(|| {
            let returned = extract_list_items_from_value(&select_val);
            (!returned.is_empty()).then_some(returned)
        });

        let out_plugin = next_items.is_none() || out_flag;
        if out_plugin {
            self.dismiss_list_session(plugin_id, feature_code, session_id)?;
        }
        let hide_main = hide_flag;
        let message = extract_headless_message(&select_val);
        Ok(SelectListResult {
            ok: true,
            out_plugin: Some(out_plugin),
            hide_main: Some(hide_main),
            message,
            items: next_items,
        })
    }
}

// Both runtime tiers wrap plugin return values in a dispatch envelope.
fn preload_result(mut value: Value) -> Value {
    if value.get("handled").is_some_and(Value::is_boolean) {
        return value
            .as_object_mut()
            .and_then(|object| object.remove("result"))
            .unwrap_or(Value::Null);
    }
    value
}

fn extract_list_items_from_value(val: &Value) -> Vec<ListItem> {
    let arr_opt = val
        .as_array()
        .or_else(|| val.get("items").and_then(Value::as_array));
    let Some(arr) = arr_opt else {
        return Vec::new();
    };
    arr.iter()
        .filter_map(|item| {
            serde_json::from_value::<ListItem>(item.clone())
                .ok()
                .or_else(|| {
                    let title = item
                        .get("title")
                        .or_else(|| item.get("name"))
                        .and_then(Value::as_str)?;
                    Some(ListItem {
                        title: title.to_string(),
                        description: item
                            .get("description")
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .to_string(),
                        icon: item
                            .get("icon")
                            .and_then(Value::as_str)
                            .map(ToString::to_string),
                        payload: item.get("payload").cloned().unwrap_or_else(|| item.clone()),
                    })
                })
        })
        .collect()
}

fn extract_headless_message(val: &Value) -> Option<String> {
    if let Some(s) = val.as_str() {
        return (!s.trim().is_empty()).then(|| s.to_string());
    }
    val.get("message")
        .or_else(|| val.get("result"))
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .map(ToString::to_string)
}

#[cfg(test)]
#[path = "list_mode_tests.rs"]
mod tests;
