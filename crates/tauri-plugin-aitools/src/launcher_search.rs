//! Launcher search dispatch and fixed-text action validation.
use crate::{
    ensure_host_webview, plugin_launch::LaunchRequest, AitoolsState, LaunchResult, PluginError,
    PluginSessionManager,
};
use aitools_ai::launcher::{
    evaluate_launcher_input, LauncherDecision, LauncherHit, PromotionReason,
    DETERMINISTIC_CONFIDENCE_THRESHOLD,
};
use aitools_core::matcher::{FixedTextRuleRef, LabelPinyin};
use aitools_js_bridge::ListPushSink;
use std::sync::Arc;

/// Searches the host launcher using the active input or attached selection.
///
/// The `webview.label()` guard runs before any work is scheduled; the search itself runs on the
/// runtime's blocking pool so a large result set never stalls Tauri's synchronous command
/// dispatch (SPEC-016-R2i). Command name, argument keys, response type and errors are unchanged.
///
/// # Errors
/// Rejects non-host callers and conflicting selections, and propagates search errors.
#[tauri::command]
#[expect(
    clippy::too_many_arguments,
    reason = "Flat Tauri IPC keys preserve existing callers"
)]
pub(crate) async fn search_features<R: tauri::Runtime>(
    query: String,
    tab_pressed: bool,
    submitted: bool,
    file_paths: Option<Vec<String>>,
    image_selected: Option<bool>,
    text_selected: Option<bool>,
    trace_id: Option<String>,
    webview: tauri::Webview<R>,
    state: tauri::State<'_, AitoolsState>,
) -> Result<LauncherDecision, String> {
    ensure_host_webview(webview.label())?;
    let sessions = Arc::clone(&state.sessions);
    tauri::async_runtime::spawn_blocking(move || {
        match (
            file_paths.as_deref(),
            image_selected.unwrap_or_default(),
            text_selected.unwrap_or_default(),
        ) {
            (None, false, false) => sessions.search_launcher_text(&query, tab_pressed, submitted),
            (Some(paths), false, false) => sessions.search_launcher_files(paths),
            (None, true, false) => sessions.search_launcher_image(),
            (None, false, true) => {
                let trace = trace_id.as_deref().unwrap_or("search-0");
                tracing::info_span!("search_pasted_text", trace_id = %trace, plugin_id = "system-launcher")
                    .in_scope(|| {
                        let result = sessions.search_launcher_pasted_text(&query);
                        tracing::info!(ok = result.is_ok(), "Fixed text search completed");
                        result
                    })
            }
            _ => return Err("Only one media selection is allowed".into()),
        }
        .map_err(|error| error.to_string())
    })
    .await
    .map_err(|error| format!("search task failed: {error}"))?
}

impl PluginSessionManager {
    /// Returns one launcher hit per matching rule for the original text.
    ///
    /// # Errors
    /// Propagates search budget, index, and availability check errors.
    pub(crate) fn search_launcher_pasted_text(
        &self,
        text: &str,
    ) -> crate::Result<LauncherDecision> {
        let matches = {
            let index = self
                .search_index
                .read()
                .map_err(|_| PluginError::LockPoisoned("search_index"))?;
            index
                .search_text_content_rules(text)?
                .into_iter()
                .map(|matched| {
                    let mut hit = LauncherHit::from_match_with_metadata(
                        matched.result,
                        Some(matched.metadata),
                    );
                    hit.text_rule = Some(matched.rule);
                    hit
                })
                .collect::<Vec<_>>()
        };
        self.attachment_search_result(matches)
    }

    /// Ranks eligible attachment hits and derives filter keys from their final titles.
    ///
    /// # Errors
    /// Propagates plugin availability check errors.
    pub(crate) fn attachment_search_result(
        &self,
        mut matches: Vec<LauncherHit>,
    ) -> crate::Result<LauncherDecision> {
        self.filter_unavailable_search_hits(&mut matches)?;
        self.enrich_and_rank_search_hits(&mut matches);
        for hit in &mut matches {
            hit.label_pinyin = LabelPinyin::from_label(&hit.label);
        }
        let top_confidence = matches.first().map_or(0.0, |hit| hit.confidence);
        Ok(LauncherDecision::DeterministicResults {
            matches,
            top_confidence,
            view: None,
        })
    }

    /// Revalidates the selected rule and launches with the exact attached text.
    ///
    /// # Errors
    /// Rejects mixed input, stale or unmatched rules, and propagates dispatch errors.
    pub(crate) fn launch_pasted_text(
        &self,
        request: LaunchRequest<'_>,
        text_rule: Option<FixedTextRuleRef>,
        sink: Option<Arc<dyn ListPushSink>>,
    ) -> crate::Result<LaunchResult> {
        let trace = request.trace_id.unwrap_or("launch-0");
        let cmd_type = tracing::info_span!(
            "validate_pasted_text", trace_id = %trace, plugin_id = %request.plugin_id
        )
        .in_scope(|| {
            let validation = self.validate_pasted_text(&request, text_rule);
            let command_index = validation
                .as_ref()
                .ok()
                .and_then(|_| text_rule.map(FixedTextRuleRef::command_index));
            tracing::info!(
                ok = validation.is_ok(),
                cmd_type = validation.as_ref().ok().copied(),
                command_index,
                "Fixed text action validation completed"
            );
            validation
        })?;
        self.launch(
            LaunchRequest {
                cmd_type: Some(cmd_type),
                ..request
            },
            sink,
        )
    }

    /// Resolves the current fixed-text action type for the requested feature.
    ///
    /// # Errors
    /// Rejects conflicting media, expired or unmatched rules, and matcher errors.
    fn validate_pasted_text(
        &self,
        request: &LaunchRequest<'_>,
        text_rule: Option<FixedTextRuleRef>,
    ) -> crate::Result<&'static str> {
        if request.file_paths.is_some()
            || request.image_data_url.is_some()
            || request.cmd_type.is_some()
        {
            return Err(PluginError::InvalidInput(
                "Text selection cannot accompany another selection or cmd type".into(),
            ));
        }
        let index = self
            .search_index
            .read()
            .map_err(|_| PluginError::LockPoisoned("search_index"))?;
        let action = if let Some(rule) = text_rule {
            index.match_fixed_text_rule(
                rule,
                request.plugin_id,
                request.feature_code,
                request.query,
            )?
        } else {
            index
                .search_text_content(request.query)?
                .into_iter()
                .find(|hit| {
                    hit.plugin_id == request.plugin_id && hit.feature_code == request.feature_code
                })
                .map(|hit| hit.match_type)
        };
        action.ok_or_else(|| {
            PluginError::InvalidInput(
                "The selected command is no longer available for this text".into(),
            )
        })
    }

    pub(crate) fn search_launcher_text(
        &self,
        query: &str,
        tab_pressed: bool,
        submitted: bool,
    ) -> crate::Result<LauncherDecision> {
        let mut decision = {
            let index = self
                .search_index
                .read()
                .map_err(|_| PluginError::LockPoisoned("search_index"))?;
            evaluate_launcher_input(
                &index,
                query,
                tab_pressed,
                submitted && query.trim().starts_with('@'),
            )?
        };
        if let LauncherDecision::DeterministicResults {
            ref mut matches,
            ref mut top_confidence,
            ref mut view,
        } = decision
        {
            self.filter_unavailable_search_hits(matches)?;
            self.enrich_and_rank_search_hits(matches);
            *view = Some(aitools_ai::launcher_view::project_search_view(
                matches, query,
            ));
            *top_confidence = matches.first().map_or(0.0, |hit| hit.confidence);
            if submitted && *top_confidence < DETERMINISTIC_CONFIDENCE_THRESHOLD {
                return Ok(LauncherDecision::PromoteToAgent {
                    reason: PromotionReason::LowDeterministicConfidence,
                    query: query.trim().to_owned(),
                });
            }
        }
        Ok(decision)
    }
}
