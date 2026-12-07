//! Verified manifest identity and lightweight source-change checks.
use aitools_core::{load_plugin_dir, LoadedPlugin};
use sha2::{Digest, Sha256};
use std::path::PathBuf;
use std::time::SystemTime;

#[cfg(test)]
thread_local! { static HASH_COUNT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) }; }

fn digest(bytes: &[u8]) -> [u8; 32] {
    #[cfg(test)]
    HASH_COUNT.with(|count| count.set(count.get() + 1));
    Sha256::digest(bytes).into()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SourceStamp {
    path: PathBuf,
    len: u64,
    modified: SystemTime,
    digest: [u8; 32],
}

impl SourceStamp {
    fn read(plugin: &LoadedPlugin) -> Option<Self> {
        let path = plugin.root_dir.join(&plugin.manifest_file);
        let before = std::fs::metadata(&path).ok()?;
        if !before.is_file() {
            return None;
        }
        let bytes = std::fs::read(&path).ok()?;
        let after = std::fs::metadata(&path).ok()?;
        let modified = before.modified().ok()?;
        if before.len() != after.len() || modified != after.modified().ok()? {
            return None;
        }
        Some(Self {
            path,
            len: after.len(),
            modified,
            digest: digest(&bytes),
        })
    }

    /// Confirm that the parsed snapshot and its stable bytes still identify the same plugin.
    pub fn from_scan(plugin: &LoadedPlugin) -> Option<Self> {
        let first = Self::read(plugin)?;
        let current = load_plugin_dir(&plugin.root_dir).ok()?;
        let second = Self::read(plugin)?;
        (first == second
            && current.id == plugin.id
            && current.manifest_file == plugin.manifest_file
            && current.manifest_json == plugin.manifest_json)
            .then_some(first)
    }

    /// Fast check for catalog and index construction; it does not parse the manifest.
    pub fn metadata_matches(&self) -> bool {
        std::fs::metadata(&self.path).ok().is_some_and(|meta| {
            meta.is_file() && meta.len() == self.len && meta.modified().ok() == Some(self.modified)
        })
    }

    /// Recheck bytes at each execution boundary, including cached runtime dispatch.
    pub fn bytes_match(&self) -> bool {
        self.metadata_matches()
            && std::fs::read(&self.path).is_ok_and(|bytes| digest(&bytes) == self.digest)
    }
}

impl crate::session::PluginSessionManager {
    /// Filters materialized search hits without holding the search-index lock.
    pub(crate) fn filter_unavailable_search_hits(
        &self,
        hits: &mut Vec<aitools_ai::launcher::LauncherHit>,
    ) -> crate::Result<()> {
        let state = self.plugin_enablement.lock()?;
        let plugins = self
            .loaded_plugins
            .read()
            .map_err(|_| crate::PluginError::LockPoisoned("loaded_plugins"))?;
        let mut allowed = std::collections::HashMap::new();
        hits.retain(|hit| {
            *allowed.entry(hit.plugin_id.clone()).or_insert_with(|| {
                if state.disabled.contains(&hit.plugin_id)
                    && !state.builtin.contains(&hit.plugin_id)
                {
                    return false;
                }
                if !plugins.contains_key(&hit.plugin_id) {
                    return true;
                }
                state
                    .sources
                    .get(&hit.plugin_id)
                    .is_some_and(|stamp| stamp.metadata_matches())
            })
        });
        Ok(())
    }

    /// Rechecks the bytes of a previously verified source before execution.
    pub(crate) fn source_current(&self, id: &str) -> bool {
        let stamp = self
            .plugin_enablement
            .lock()
            .ok()
            .and_then(|state| state.sources.get(id).cloned());
        stamp.is_some_and(|stamp| stamp.bytes_match())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spec_015_r9_catalog_home_and_index_do_not_hash_manifests() {
        let dir = tempfile::TempDir::new().unwrap();
        let plugin = dir.path().join("plugin");
        std::fs::create_dir_all(&plugin).unwrap();
        std::fs::write(
            plugin.join("plugin.json"),
            r#"{"name":"fixture","version":"1","features":[{"code":"run","cmds":["run"]}]}"#,
        )
        .unwrap();
        let state = crate::AitoolsState::open(dir.path().join("db"), None, &[]).unwrap();
        state.sessions.sync_plugins_directory(&plugin);
        HASH_COUNT.with(|count| count.set(0));
        state.sessions.indexed_plugin_catalog().unwrap();
        let _ = state.sessions.featured_home_items(36);
        state.sessions.rebuild_search_index().unwrap();
        assert_eq!(HASH_COUNT.with(|count| count.get()), 0);
    }

    #[test]
    fn spec_015_r9_source_hash_detects_same_size_and_mtime_change() {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("plugin.json");
        let first = r#"{"name":"first-plugin","version":"1","features":[]}"#;
        let second = r#"{"name":"other-plugin","version":"1","features":[]}"#;
        assert_eq!(first.len(), second.len());
        std::fs::write(&path, first).unwrap();
        let plugin = load_plugin_dir(dir.path()).unwrap();
        let stamp = SourceStamp::from_scan(&plugin).unwrap();
        std::fs::write(&path, second).unwrap();
        std::fs::File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_times(std::fs::FileTimes::new().set_modified(stamp.modified))
            .unwrap();
        assert!(stamp.metadata_matches());
        assert!(!stamp.bytes_match());
    }
}
