//! Real application and plugin-manifest corpus for the native launcher controls.

use std::{path::PathBuf, sync::Arc, time::Instant};

use aitools_core::{
    scan_plugins_dir, Cmd, CmdType, FeatureEntry, FeatureSearchIndex, LoadedPlugin,
};
use aitools_native::app_catalog::AppCatalog;
use anyhow::ensure;

pub struct ResidentCatalog {
    // Retain the app metadata the launcher would need to resolve a selection.
    _apps: Option<AppCatalog>,
    pub index: Arc<FeatureSearchIndex>,
    pub app_count: usize,
    pub plugin_count: usize,
}

impl ResidentCatalog {
    pub fn load(roots: Vec<PathBuf>) -> anyhow::Result<Self> {
        Self::load_with(roots, None, |_| {})
    }

    /// With `declared_alias_bytes`, the owner uses a plugin-only declared text catalog.
    /// Full-corpus controls still load and verify the system application entries.
    pub fn load_with(
        roots: Vec<PathBuf>,
        declared_alias_bytes: Option<usize>,
        mut observe_plugin: impl FnMut(&LoadedPlugin),
    ) -> anyhow::Result<Self> {
        ensure!(
            !roots.is_empty(),
            "supply at least one plugin directory root"
        );
        let (catalog, app_count, mut features) = if declared_alias_bytes.is_some() {
            (None, 0, Vec::new())
        } else {
            let (catalog, features) = system_features()?;
            (Some(catalog), features.len(), features)
        };
        let mut plugin_count = 0;
        for root in roots {
            for plugin in scan_plugins_dir(&root)? {
                observe_plugin(&plugin);
                let mut entries = plugin.to_feature_entries();
                if let Some(max_bytes) = declared_alias_bytes {
                    retain_declared_aliases(&plugin, &mut entries, max_bytes);
                }
                features.extend(entries);
                plugin_count += 1;
            }
        }
        ensure!(plugin_count != 0, "no fixture manifests were loaded");
        let index = FeatureSearchIndex::try_build(&features)?;
        if let Some(first_app) = features.get(..app_count).and_then(|apps| apps.first()) {
            ensure!(
                index
                    .search_checked(&first_app.label)?
                    .iter()
                    .any(|hit| hit.plugin_id == "system-apps"),
                "catalog app missing from search"
            );
        }
        Ok(Self {
            _apps: catalog,
            index: Arc::new(index),
            app_count,
            plugin_count,
        })
    }
}

fn system_features() -> anyhow::Result<(AppCatalog, Vec<FeatureEntry>)> {
    let mut catalog = AppCatalog::default_platform()?;
    let apps = catalog.snapshot(Instant::now())?;
    ensure!(!apps.is_empty(), "application catalog is empty");
    let features: Vec<_> = apps
        .iter()
        .map(|app| FeatureEntry {
            code: format!("app:{}", app.name),
            plugin_id: "system-apps".into(),
            plugin_name: "Application".into(),
            label: app.name.clone(),
            icon: None,
            explain: app.bundle_id.clone().unwrap_or_else(|| app.path.clone()),
            cmds: std::iter::once(Cmd::Text(app.name.clone()))
                .chain(
                    app.aliases
                        .iter()
                        .filter(|alias| !alias.eq_ignore_ascii_case(&app.name))
                        .cloned()
                        .map(Cmd::Text),
                )
                .collect(),
            main_push: false,
            priority: 75,
        })
        .collect();
    Ok((catalog, features))
}

// Manifest conversion can synthesize a label or plugin/tool keyword when commands
// are absent. Such entries are useful for general search but cannot be launched
// through the companion's exact-alias contract.
fn retain_declared_aliases(
    plugin: &LoadedPlugin,
    entries: &mut Vec<FeatureEntry>,
    max_bytes: usize,
) {
    let declared = plugin
        .v1
        .as_ref()
        .map(|v| &v.features)
        .or_else(|| plugin.v2.as_ref().map(|v| &v.features));
    entries.retain_mut(|entry| {
        let Some(feature) =
            declared.and_then(|features| features.iter().find(|v| v.code == entry.code))
        else {
            return false;
        };
        if feature.cmds.is_empty() {
            return false;
        }
        entry.cmds.retain(|cmd| match cmd {
            Cmd::Text(alias) => {
                !alias.is_empty() && alias.trim() == alias && alias.len() <= max_bytes
            }
            Cmd::Typed(rule) => rule.type_ == CmdType::Regex && plugin.wasm_entry.is_none(),
        });
        !entry.cmds.is_empty()
    });
}
