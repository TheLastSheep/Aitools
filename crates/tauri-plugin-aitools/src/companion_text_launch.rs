//! Revalidate text selections inside the no-main companion before plugin dispatch.

use aitools_core::LoadedPlugin;

use crate::{LaunchResult, PluginError, PluginSessionManager};

const FIELD_BYTES: usize = 1_024;

impl PluginSessionManager {
    /// Launches a known HTML plugin using one of its exact installed text aliases.
    ///
    /// # Errors
    /// Rejects non-HTML manifests, implicit text rules, invalid fields and stale rows.
    #[doc(hidden)]
    pub fn launch_companion_html_alias(
        &self,
        plugin: &str,
        feature: &str,
        query: &str,
        trace_id: &str,
    ) -> crate::Result<LaunchResult> {
        self.revalidate_and_launch(plugin, feature, query, trace_id, true)
    }

    /// Launches one indexed text result received by a trusted native companion controller.
    ///
    /// This is not a WebView command. The controller owns framing, authentication and
    /// any tighter experiment allowlist. Only the host can resolve the launch route.
    ///
    /// # Errors
    /// Returns an error for invalid input, a stale target, or a normal plugin launch failure.
    #[doc(hidden)]
    pub fn launch_companion_text(
        &self,
        plugin: &str,
        feature: &str,
        query: &str,
        trace_id: &str,
    ) -> crate::Result<LaunchResult> {
        self.revalidate_and_launch(plugin, feature, query, trace_id, false)
    }

    fn revalidate_and_launch(
        &self,
        plugin: &str,
        feature: &str,
        query: &str,
        trace_id: &str,
        html_alias_only: bool,
    ) -> crate::Result<LaunchResult> {
        let installed = self.checked_companion_text(plugin, feature, query, html_alias_only)?;
        if html_alias_only && installed.main.is_none() {
            return Err(stale_selection());
        }
        self.launch_item(feature, plugin, query, None, Some(trace_id), None)
    }

    pub(super) fn checked_companion_text(
        &self,
        plugin: &str,
        feature: &str,
        query: &str,
        exact_alias: bool,
    ) -> crate::Result<LoadedPlugin> {
        validate_target(plugin, feature, query)?;
        let target_indexed = self
            .search_index
            .read()
            .map_err(|_| PluginError::LockPoisoned("search_index"))?
            .search_checked(query)?
            .iter()
            .any(|hit| {
                hit.plugin_id == plugin
                    && hit.feature_code == feature
                    && (!exact_alias || hit.match_type == "exact")
            });
        if !target_indexed {
            return Err(stale_selection());
        }
        let installed = self.loaded_plugin(plugin).ok_or_else(stale_selection)?;
        let declared = crate::plugin_launch::declared_feature(&installed, feature)
            .ok_or_else(stale_selection)?;
        if exact_alias && !declared.cmds.iter().any(|cmd| {
            matches!(cmd, aitools_core::Cmd::Text(name) if name.eq_ignore_ascii_case(query))
        }) {
            return Err(stale_selection());
        }
        Ok(installed)
    }

    pub(super) fn checked_companion_regex(
        &self,
        plugin: &str,
        feature: &str,
        query: &str,
    ) -> crate::Result<LoadedPlugin> {
        validate_target(plugin, feature, query)?;
        let installed = self.loaded_plugin(plugin).ok_or_else(stale_selection)?;
        let declared = crate::plugin_launch::declared_feature(&installed, feature)
            .ok_or_else(stale_selection)?;
        if !declared.cmds.iter().any(|cmd| {
            matches!(cmd, aitools_core::Cmd::Typed(rule)
            if rule.type_ == aitools_core::CmdType::Regex)
        }) || declared.cmds.iter().any(|cmd| {
            matches!(cmd, aitools_core::Cmd::Text(alias)
                if alias.eq_ignore_ascii_case(query.trim()))
        }) {
            return Err(stale_selection());
        }
        let matches = self
            .search_index
            .read()
            .map_err(|_| PluginError::LockPoisoned("search_index"))?
            .search_text_content(query)?
            .iter()
            .any(|hit| {
                hit.match_type == "regex" && hit.plugin_id == plugin && hit.feature_code == feature
            });
        if !matches {
            return Err(stale_selection());
        }
        Ok(installed)
    }
}

fn validate_target(plugin: &str, feature: &str, query: &str) -> crate::Result<()> {
    if [plugin, feature, query]
        .into_iter()
        .any(|field| field.len() > FIELD_BYTES || field.trim().is_empty())
        || plugin == "system-apps"
        || feature.starts_with("app:")
        || feature.starts_with("macro:")
    {
        return Err(PluginError::InvalidInput(
            "invalid companion text selection".into(),
        ));
    }
    Ok(())
}

fn stale_selection() -> PluginError {
    PluginError::NotFound("companion text selection no longer matches".into())
}

#[cfg(test)]
mod tests {
    use std::{fs, sync::Arc};

    use aitools_js_bridge::PreloadExecutionMode;

    use crate::session::NoopWindowController;

    use super::*;
    use crate::AitoolsState;

    #[test]
    fn spec_016_companion_html_alias_refuses_implicit_and_stale_commands() {
        let dir = tempfile::tempdir().unwrap();
        let plugin = dir.path().join("native-html-fixture");
        fs::create_dir(&plugin).unwrap();
        fs::write(
            plugin.join("index.html"),
            "<!doctype html><title>fixture</title>",
        )
        .unwrap();
        fs::write(plugin.join("plugin.json"), r#"{
            "name":"native-html-fixture","version":"1.0.0","main":"index.html",
            "features":[{"code":"open","cmds":["Example",{"type":"over","label":"Arbitrary text","minLength":1}]}]
        }"#).unwrap();
        let state = AitoolsState::open(dir.path().join("db"), None, &[]).unwrap();
        let sessions = &state.sessions;
        let controller = Arc::new(NoopWindowController::default());
        sessions.set_window_controller(controller.clone());
        assert_eq!(sessions.sync_plugins_directory(&plugin).indexed_plugins, 1);
        let launch = |query| {
            sessions.launch_companion_html_alias(
                "native-html-fixture",
                "open",
                query,
                "native-html-alias-test",
            )
        };
        for query in ["Examp", "unrelated input"] {
            assert!(matches!(launch(query), Err(PluginError::NotFound(_))));
        }
        assert!(controller.opened_windows.lock().unwrap().is_empty());
        assert!(
            matches!(launch("example").unwrap(), LaunchResult::OpenedWindow { plugin_id, .. }
            if plugin_id == "native-html-fixture")
        );
        sessions
            .loaded_plugins
            .write()
            .unwrap()
            .get_mut("native-html-fixture")
            .unwrap()
            .v1
            .as_mut()
            .unwrap()
            .features[0]
            .cmds
            .retain(|cmd| !matches!(cmd, aitools_core::Cmd::Text(_)));
        assert!(matches!(launch("example"), Err(PluginError::NotFound(_))));
        assert_eq!(controller.opened_windows.lock().unwrap().len(), 1);
    }

    #[test]
    fn spec_016_companion_text_launch_revalidates_selection() {
        let dir = tempfile::tempdir().unwrap();
        let plugin = dir.path().join("native-text-fixture");
        fs::create_dir(&plugin).unwrap();
        fs::write(
            plugin.join("plugin.json"),
            r#"{"name":"native-text-fixture","version":"1.0.0","preload":"preload.js",
                "features":[{"code":"only","cmds":["Example Feature"]}]}"#,
        )
        .unwrap();
        fs::write(
            plugin.join("preload.js"),
            "window.exports = {only: {mode: 'none', args: {enter(action) { \
             return {message: `${action.code}:${action.type}:${action.payload}`}; }}}};",
        )
        .unwrap();
        let state = AitoolsState::open(dir.path().join("db"), None, &[]).unwrap();
        let sessions = &state.sessions;
        sessions.set_execution_mode(PreloadExecutionMode::PureRustOnly);
        assert_eq!(sessions.sync_plugins_directory(&plugin).indexed_plugins, 1);
        let launch = |plugin, feature, query| {
            sessions.launch_companion_text(plugin, feature, query, "native-selection-test")
        };

        for (plugin, feature, query) in [
            ("native-text-fixture", "other", "Example"),
            ("other", "only", "Example"),
            ("native-text-fixture", "only", "zzzzzzzz"),
        ] {
            assert!(matches!(
                launch(plugin, feature, query),
                Err(PluginError::NotFound(_))
            ));
        }
        let oversize = "界".repeat(342);
        for (plugin, feature, query) in [
            ("native-text-fixture", "only", "   "),
            ("native-text-fixture", "only", oversize.as_str()),
            ("system-apps", "only", "Example"),
            ("native-text-fixture", "app:Finder", "Example"),
            ("native-text-fixture", "macro:some", "Example"),
        ] {
            assert!(matches!(
                launch(plugin, feature, query),
                Err(PluginError::InvalidInput(_))
            ));
        }
        let result = launch("native-text-fixture", "only", "Example").unwrap();
        assert!(matches!(result, LaunchResult::ExecutedHeadless {
            plugin_id, feature_code, message: Some(message), ..
        } if plugin_id == "native-text-fixture" && feature_code == "only" && message == "only:text:Example"));

        // Simulate a selected row remaining indexed after the feature was removed.
        let mut installed = sessions.loaded_plugins.write().unwrap();
        installed
            .get_mut("native-text-fixture")
            .unwrap()
            .v1
            .as_mut()
            .unwrap()
            .features
            .clear();
        drop(installed);
        assert!(matches!(
            launch("native-text-fixture", "only", "Example"),
            Err(PluginError::NotFound(_))
        ));
    }
}
