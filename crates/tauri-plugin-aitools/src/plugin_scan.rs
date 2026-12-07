//! Read-only source scanning and indexed catalog publication.
use crate::session::{PluginSessionManager, SyncZtoolsResult};
use aitools_core::{current_ztools_platform, load_plugin_dir, LoadedPlugin};
use std::path::Path;

/// Runs the scan span in the worker thread; no entered span crosses an await.
pub(crate) fn scan_with_trace(
    sessions: &PluginSessionManager,
    dir: &Path,
    trace_id: &str,
) -> SyncZtoolsResult {
    let _span = tracing::info_span!("plugin_scan", plugin_id = "system", %trace_id).entered();
    sessions.sync_plugins_directory(dir)
}

impl PluginSessionManager {
    /// Scans `dir` read-only for `aitools.manifest.json` / `plugin.json` plugins without mutating files (`INV-ZTOOLS-IMMUTABLE`).
    pub fn sync_plugins_directory(&self, dir: &Path) -> SyncZtoolsResult {
        self.scan_plugins_directory(dir, false)
    }

    /// Indexes bundled plugins and protects them from disabling.
    pub fn sync_builtin_plugins_directory(&self, dir: &Path) -> SyncZtoolsResult {
        self.scan_plugins_directory(dir, true)
    }

    fn invalidate_scan_scope(&self, dir: &Path) {
        let scope = std::fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf());
        if let (Ok(mut control), Ok(plugins)) =
            (self.plugin_enablement.lock(), self.loaded_plugins.read())
        {
            for plugin in plugins
                .values()
                .filter(|plugin| plugin.root_dir == scope || plugin.root_dir.starts_with(&scope))
            {
                control.sources.remove(&plugin.id);
            }
        }
        let _ = self.rebuild_search_index();
    }

    fn scan_plugins_directory(&self, dir: &Path, builtin: bool) -> SyncZtoolsResult {
        let dir_str = dir.to_string_lossy().to_string();
        let mut errors = Vec::new();
        let mut indexed_plugins = 0usize;
        let mut indexed_features = 0usize;

        if !dir.is_dir() {
            self.invalidate_scan_scope(dir);
            return SyncZtoolsResult {
                dir: dir_str,
                indexed_plugins: 0,
                indexed_features: 0,
                errors: vec![format!(
                    "plugin directory does not exist: {}",
                    dir.display()
                )],
            };
        }

        let entries = match std::fs::read_dir(dir) {
            Ok(rd) => rd,
            Err(err) => {
                self.invalidate_scan_scope(dir);
                return SyncZtoolsResult {
                    dir: dir_str,
                    indexed_plugins: 0,
                    indexed_features: 0,
                    errors: vec![format!("failed to read {}: {err}", dir.display())],
                };
            }
        };

        let mut control = match self.plugin_enablement.lock() {
            Ok(control) => control,
            Err(err) => {
                return SyncZtoolsResult {
                    dir: dir_str,
                    indexed_plugins: 0,
                    indexed_features: 0,
                    errors: vec![err.to_string()],
                }
            }
        };
        let scope = std::fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf());
        if let Ok(plugins) = self.loaded_plugins.read() {
            for plugin in plugins.values().filter(|plugin| {
                plugin.root_dir == scope || plugin.root_dir.parent() == Some(scope.as_path())
            }) {
                if control
                    .sources
                    .get(&plugin.id)
                    .is_none_or(|stamp| !stamp.metadata_matches())
                {
                    control.sources.remove(&plugin.id);
                    if !plugin.root_dir.join(&plugin.manifest_file).is_file() {
                        errors.push(format!("{}: plugin manifest is missing", plugin.id));
                    }
                }
            }
        }
        let mut persisted = match crate::plugin_catalog::load_catalog(&self.storage) {
            Ok(records) => records,
            Err(err) => {
                return SyncZtoolsResult {
                    dir: dir_str,
                    indexed_plugins: 0,
                    indexed_features: 0,
                    errors: vec![err.to_string()],
                }
            }
        };
        let mut loaded_batch: Vec<(LoadedPlugin, crate::plugin_source::SourceStamp)> = Vec::new();
        let mut subdirs: Vec<std::path::PathBuf> = entries
            .filter_map(|e| e.ok().map(|entry| entry.path()))
            .filter(|p| {
                p.is_dir()
                    && !p
                        .file_name()
                        .and_then(|n| n.to_str())
                        .is_some_and(|n| n.starts_with('.'))
            })
            .collect();
        subdirs.sort();

        // Also allow syncing a single plugin directory directly when passed to `sync_ztools_dir`.
        if dir.join("plugin.json").is_file() || dir.join("aitools.manifest.json").is_file() {
            subdirs.clear();
            subdirs.push(dir.to_path_buf());
        }

        let platform = current_ztools_platform();
        for plugin_dir in subdirs {
            if !plugin_dir.join("plugin.json").is_file()
                && !plugin_dir.join("aitools.manifest.json").is_file()
            {
                continue;
            }
            match load_plugin_dir(&plugin_dir) {
                Ok(plugin) => {
                    let previous_id = self.loaded_plugins.read().ok().and_then(|plugins| {
                        plugins
                            .values()
                            .find(|old| old.root_dir == plugin.root_dir && old.id != plugin.id)
                            .map(|old| old.id.clone())
                    });
                    if let Some(previous_id) = previous_id {
                        control.sources.remove(&previous_id);
                        errors.push(format!("{previous_id}: source plugin ID changed"));
                        continue;
                    }
                    let Some(stamp) = crate::plugin_source::SourceStamp::from_scan(&plugin) else {
                        control.sources.remove(&plugin.id);
                        errors.push(format!("{}: source changed during scan", plugin.id));
                        continue;
                    };
                    if plugin.id == "system-apps" {
                        errors.push("system-apps: reserved plugin ID".into());
                        continue;
                    }
                    let (already_loaded, conflict) = match self.loaded_plugins.read() {
                        Ok(plugins) => (
                            plugins.contains_key(&plugin.id),
                            plugins
                                .get(&plugin.id)
                                .is_some_and(|existing| existing.root_dir != plugin.root_dir),
                        ),
                        Err(_) => {
                            errors.push("loaded plugin lock poisoned".into());
                            continue;
                        }
                    };
                    let conflict = conflict
                        || loaded_batch.iter().any(|(existing, _)| {
                            existing.id == plugin.id && existing.root_dir != plugin.root_dir
                        });
                    let recorded_conflict = !builtin
                        && persisted.iter().any(|record| {
                            record.id == plugin.id && Path::new(&record.source) != plugin.root_dir
                        });
                    if conflict || recorded_conflict {
                        errors.push(format!(
                            "{}: plugin ID conflicts with another root",
                            plugin.id
                        ));
                        continue;
                    }
                    let active_list = match self.active_list_session_by_plugin.lock() {
                        Ok(sessions) => sessions.contains_key(&plugin.id),
                        Err(_) => {
                            errors.push("active list lock poisoned".into());
                            continue;
                        }
                    };
                    if already_loaded
                        && (crate::plugin_enablement::PluginEnablement::is_busy(
                            &control, &plugin.id,
                        ) || active_list
                            || self.window_controller().has_plugin_window(&plugin.id))
                    {
                        errors.push(format!(
                            "{}: plugin is active; close it before rescanning",
                            plugin.id
                        ));
                        continue;
                    }
                    if !builtin {
                        let mut next = persisted.clone();
                        next.retain(|record| record.id != plugin.id);
                        next.push(crate::plugin_catalog::CatalogRecord::from_plugin(&plugin));
                        if let Err(err) = crate::plugin_catalog::save_catalog(&self.storage, &next)
                        {
                            errors
                                .push(format!("{}: catalog persistence failed: {err}", plugin.id));
                            continue;
                        }
                        persisted = next;
                    }
                    if let Err(err) = self.mounts.register_root(&plugin.id, &plugin.root_dir) {
                        errors.push(format!("{}: mount failed: {err}", plugin.id));
                        continue;
                    }
                    if builtin {
                        control.builtin.insert(plugin.id.clone());
                    }
                    indexed_plugins += 1;
                    indexed_features +=
                        plugin.to_feature_entries_for_platform(Some(platform)).len();
                    loaded_batch.push((plugin, stamp));
                }
                Err(err) => {
                    let failed_root =
                        std::fs::canonicalize(&plugin_dir).unwrap_or_else(|_| plugin_dir.clone());
                    if let Ok(plugins) = self.loaded_plugins.read() {
                        for plugin in plugins
                            .values()
                            .filter(|plugin| plugin.root_dir == failed_root)
                        {
                            control.sources.remove(&plugin.id);
                        }
                    }
                    errors.push(format!("{}: {err}", plugin_dir.display()));
                }
            }
        }

        match self.loaded_plugins.write() {
            Ok(mut guard) => {
                for (plugin, stamp) in loaded_batch {
                    control.sources.insert(plugin.id.clone(), stamp);
                    guard.insert(plugin.id.clone(), plugin);
                }
            }
            Err(_) => {
                errors.push("loaded plugin lock poisoned".into());
                indexed_plugins = 0;
                indexed_features = 0;
            }
        }
        drop(control);
        if let Err(err) = self.rebuild_search_index() {
            errors.push(format!("search index rebuild failed: {err}"));
        }

        SyncZtoolsResult {
            dir: dir_str,
            indexed_plugins,
            indexed_features,
            errors,
        }
    }
}
