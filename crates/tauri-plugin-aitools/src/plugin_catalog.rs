//! Host-only indexed plugin catalog and enablement transactions.
use serde::{Deserialize, Serialize};
use tracing::info_span;

use crate::plugin_enablement::PluginEnablement;
use crate::session::PluginSessionManager;
use crate::{AitoolsState, PluginError};
use tauri::{Runtime, State, Webview};

const CATALOG_KEY: &str = "indexed_plugin_catalog";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct CatalogRecord {
    pub id: String,
    pub name: String,
    pub version: String,
    pub source: String,
    pub tier: String,
    pub permissions: Vec<String>,
    pub feature_count: usize,
}

impl CatalogRecord {
    pub fn from_plugin(plugin: &aitools_core::LoadedPlugin) -> Self {
        Self {
            id: plugin.id.clone(),
            name: plugin.name.clone(),
            version: plugin.version.clone(),
            source: plugin.root_dir.to_string_lossy().into_owned(),
            tier: format!("{:?}", plugin.tier),
            permissions: plugin.permissions.clone(),
            feature_count: plugin
                .to_feature_entries_for_platform(Some(aitools_core::current_ztools_platform()))
                .len(),
        }
    }
}

pub(crate) fn load_catalog(
    storage: &aitools_core::StorageEngine,
) -> crate::Result<Vec<CatalogRecord>> {
    match storage.get_setting(CATALOG_KEY)? {
        Some(value) => Ok(serde_json::from_value(value)?),
        None => Ok(Vec::new()),
    }
}

pub(crate) fn save_catalog(
    storage: &aitools_core::StorageEngine,
    records: &[CatalogRecord],
) -> crate::Result<()> {
    storage.set_setting(CATALOG_KEY, &serde_json::to_value(records)?)?;
    Ok(())
}

#[derive(Debug, Clone, Serialize)]
pub(crate) struct IndexedPlugin {
    pub(crate) id: String,
    name: String,
    version: String,
    source: String,
    tier: String,
    permissions: Vec<String>,
    feature_count: usize,
    builtin: bool,
    pub(crate) enabled: bool,
    pub(crate) available: bool,
}

#[derive(Debug, Serialize)]
pub(crate) struct EnablementResult {
    warning: Option<String>,
}

impl PluginSessionManager {
    pub(crate) fn indexed_plugin_catalog(&self) -> crate::Result<Vec<IndexedPlugin>> {
        let state = self.plugin_enablement.lock()?;
        let plugins = self
            .loaded_plugins
            .read()
            .map_err(|_| PluginError::LockPoisoned("loaded_plugins"))?;
        let mut output: Vec<_> = plugins
            .values()
            .map(|plugin| {
                let builtin = state.builtin.contains(&plugin.id);
                IndexedPlugin {
                    id: plugin.id.clone(),
                    name: plugin.name.clone(),
                    version: plugin.version.clone(),
                    source: plugin.root_dir.to_string_lossy().into_owned(),
                    tier: format!("{:?}", plugin.tier),
                    permissions: plugin.permissions.clone(),
                    feature_count: plugin
                        .to_feature_entries_for_platform(Some(
                            aitools_core::current_ztools_platform(),
                        ))
                        .len(),
                    builtin,
                    enabled: builtin || !state.disabled.contains(&plugin.id),
                    available: state
                        .sources
                        .get(&plugin.id)
                        .is_some_and(|stamp| stamp.metadata_matches()),
                }
            })
            .collect();
        for record in load_catalog(&self.storage)? {
            if plugins.contains_key(&record.id) {
                continue;
            }
            output.push(IndexedPlugin {
                id: record.id.clone(),
                name: record.name,
                version: record.version,
                source: record.source,
                tier: record.tier,
                permissions: record.permissions,
                feature_count: record.feature_count,
                builtin: false,
                enabled: !state.disabled.contains(&record.id),
                available: false,
            });
        }
        output.sort_by(|a, b| {
            a.name
                .to_lowercase()
                .cmp(&b.name.to_lowercase())
                .then(a.id.cmp(&b.id))
        });
        Ok(output)
    }

    pub(crate) fn set_indexed_plugin_enabled(
        &self,
        id: &str,
        enabled: bool,
        trace_id: &str,
    ) -> crate::Result<EnablementResult> {
        let _span = info_span!("plugin_enablement", plugin_id = %id, %trace_id).entered();
        let mut state = self.plugin_enablement.lock()?;
        let loaded = self
            .loaded_plugins
            .read()
            .map_err(|_| PluginError::LockPoisoned("loaded_plugins"))?
            .contains_key(id);
        let recorded = load_catalog(&self.storage)?
            .iter()
            .any(|record| record.id == id);
        if !loaded && !recorded {
            return Err(PluginError::NotFound(format!(
                "plugin '{id}' is not indexed"
            )));
        }
        if enabled
            && (!loaded
                || state
                    .sources
                    .get(id)
                    .is_none_or(|stamp| !stamp.bytes_match()))
        {
            return Err(PluginError::InvalidInput(
                "插件来源不可用，请修复并重新扫描后启用".into(),
            ));
        }
        if state.builtin.contains(id) {
            return Err(PluginError::InvalidInput("内置插件不可禁用".into()));
        }
        if PluginEnablement::is_busy(&state, id)
            || self
                .active_list_session_by_plugin
                .lock()
                .map_err(|_| PluginError::LockPoisoned("active_list_session_by_plugin"))?
                .contains_key(id)
            || self.window_controller().has_plugin_window(id)
        {
            return Err(PluginError::InvalidInput(
                "插件正在运行或处理中，请先退出插件后重试".into(),
            ));
        }
        let mut preloads = self
            .preload_sessions
            .lock()
            .map_err(|_| PluginError::LockPoisoned("preload_sessions"))?;
        let mut disabled = state.disabled.clone();
        if enabled {
            disabled.remove(id);
        } else {
            disabled.insert(id.to_owned());
        }
        let next_index = self.build_search_index(&disabled, &state.builtin, &state.sources)?;
        let mut index = self
            .search_index
            .write()
            .map_err(|_| PluginError::LockPoisoned("search_index"))?;
        PluginEnablement::commit(&mut state, &mut *index, disabled, next_index, |next| {
            PluginEnablement::persist(&self.storage, next)
        })?;
        let old = if enabled { None } else { preloads.remove(id) };
        let transition = old
            .as_ref()
            .map(|_| self.plugin_enablement.reserve_transition(&mut state, id));
        drop(index);
        drop(preloads);
        drop(state);
        let warning = old.and_then(|old| match old.runtime.shutdown() {
            Ok(()) => None,
            Err(err) => {
                tracing::warn!(plugin_id = %id, %trace_id, error = %err, "disabled plugin preload shutdown failed");
                Some("插件已禁用，但后台退出失败；已发起的外部任务可能仍运行".to_owned())
            }
        });
        drop(transition);
        Ok(EnablementResult { warning })
    }
}

pub(crate) fn ensure_management_host(label: &str) -> Result<(), String> {
    if matches!(label, "main" | "dsh") {
        Ok(())
    } else {
        Err("forbidden: plugin management is host-only".into())
    }
}

#[tauri::command]
pub(crate) async fn indexed_plugin_catalog<R: Runtime>(
    trace_id: String,
    webview: Webview<R>,
    state: State<'_, AitoolsState>,
) -> Result<Vec<IndexedPlugin>, String> {
    ensure_management_host(webview.label())?;
    let sessions = std::sync::Arc::clone(&state.sessions);
    tauri::async_runtime::spawn_blocking(move || {
        let _span = info_span!("plugin_catalog", plugin_id = "system", %trace_id).entered();
        sessions
            .indexed_plugin_catalog()
            .map_err(|err| err.to_string())
    })
    .await
    .map_err(|err| format!("plugin catalog task failed: {err}"))?
}

#[tauri::command]
pub(crate) async fn set_indexed_plugin_enabled<R: Runtime>(
    plugin_id: String,
    enabled: bool,
    trace_id: String,
    webview: Webview<R>,
    state: State<'_, AitoolsState>,
) -> Result<EnablementResult, String> {
    ensure_management_host(webview.label())?;
    let sessions = std::sync::Arc::clone(&state.sessions);
    tauri::async_runtime::spawn_blocking(move || {
        sessions
            .set_indexed_plugin_enabled(&plugin_id, enabled, &trace_id)
            .map_err(|err| err.to_string())
    })
    .await
    .map_err(|err| format!("plugin enablement task failed: {err}"))?
}
