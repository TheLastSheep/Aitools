//! ZTools image trigger matching and action construction for the desktop launcher.

use aitools_ai::launcher::{LauncherDecision, LauncherHit};
use serde_json::{json, Value};

use crate::{PluginError, PluginSessionManager};

impl PluginSessionManager {
    pub(crate) fn search_launcher_image(&self) -> crate::Result<LauncherDecision> {
        let matches = {
            let index = self
                .search_index
                .read()
                .map_err(|_| PluginError::LockPoisoned("search_index"))?;
            index
                .search_image_content()
                .into_iter()
                .map(|hit| LauncherHit::from_match_with_index(hit, &index))
                .collect::<Vec<_>>()
        };
        self.attachment_search_result(matches)
    }

    pub(crate) fn image_launch_action(
        &self,
        plugin_id: &str,
        code: &str,
        data_url: &str,
    ) -> crate::Result<Value> {
        let matches = self
            .search_index
            .read()
            .map_err(|_| PluginError::LockPoisoned("search_index"))?
            .search_image_content()
            .into_iter()
            .any(|hit| hit.plugin_id == plugin_id && hit.feature_code == code);
        if !matches {
            return Err(PluginError::InvalidInput(
                "This command does not accept images".into(),
            ));
        }
        aitools_native::launcher_image::validate_pasted_image(data_url)
            .map_err(|err| PluginError::InvalidInput(err.to_string()))?;
        Ok(json!({"code": code, "type": "img", "payload": data_url, "from": "main"}))
    }
}
