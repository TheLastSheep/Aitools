//! Native file selection hydration and ZTools `files` matching at the launcher boundary.

use std::path::Path;

use aitools_ai::launcher::{LauncherDecision, LauncherHit};
use aitools_core::{
    matcher::validate_files, MediaFile, MAX_MEDIA_FILES, MAX_MEDIA_PATH_BYTES,
    MAX_MEDIA_PATH_TOTAL_BYTES,
};
use serde_json::{json, Value};

use crate::{session::PluginSessionManager, PluginError};

impl PluginSessionManager {
    pub(crate) fn search_launcher_files(
        &self,
        paths: &[String],
    ) -> crate::Result<LauncherDecision> {
        let files = resolve_paths(paths)?;
        let mut matches = {
            let index = self
                .search_index
                .read()
                .map_err(|_| PluginError::LockPoisoned("search_index"))?;
            index
                .search_file_content(&files)?
                .into_iter()
                .map(|hit| LauncherHit::from_match_with_index(hit, &index))
                .collect::<Vec<_>>()
        };
        self.enrich_and_rank_search_hits(&mut matches);
        let top_confidence = matches.first().map_or(0.0, |hit| hit.confidence);
        Ok(LauncherDecision::DeterministicResults {
            matches,
            top_confidence,
        })
    }

    pub(crate) fn file_launch_action(
        &self,
        plugin_id: &str,
        code: &str,
        paths: &[String],
    ) -> crate::Result<Value> {
        let files = resolve_paths(paths)?;
        let index = self
            .search_index
            .read()
            .map_err(|_| PluginError::LockPoisoned("search_index"))?;
        let is_match = index
            .search_file_content(&files)?
            .iter()
            .any(|hit| hit.plugin_id == plugin_id && hit.feature_code == code);
        if !is_match {
            return Err(PluginError::InvalidInput(
                "The selected files no longer match this command".into(),
            ));
        }
        Ok(json!({"code": code, "type": "files", "payload": files, "from": "main"}))
    }
}

fn resolve_paths(paths: &[String]) -> crate::Result<Vec<MediaFile>> {
    if paths.len() > MAX_MEDIA_FILES {
        return Err(PluginError::InvalidInput("Too many selected files".into()));
    }
    let mut total = 0;
    let mut files = Vec::with_capacity(paths.len());
    for raw in paths {
        total += raw.len().min(MAX_MEDIA_PATH_TOTAL_BYTES + 1);
        let path = Path::new(raw);
        if total > MAX_MEDIA_PATH_TOTAL_BYTES
            || raw.len() > MAX_MEDIA_PATH_BYTES
            || !path.is_absolute()
        {
            return Err(PluginError::InvalidInput(
                "Invalid or oversized selection path".into(),
            ));
        }
        let name = path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or(raw);
        let meta = path
            .metadata()
            .map_err(|err| PluginError::InvalidInput(format!("Cannot access {name}: {err}")))?;
        files.push(MediaFile {
            path: raw.clone(),
            name: name.to_owned(),
            is_file: meta.is_file(),
            is_directory: meta.is_dir(),
        });
    }
    validate_files(&files)?;
    Ok(files)
}
