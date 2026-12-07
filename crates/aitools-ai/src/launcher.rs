//! Dual-mode launcher decision engine (`SPEC-007-R1`, `SPEC-007-R2`).

use aitools_core::{
    matcher::{FixedTextRuleRef, LabelPinyin},
    FeatureEntry, FeatureMeta, FeatureSearchIndex, MatchResult,
};
use serde::{Deserialize, Serialize};

pub const DETERMINISTIC_CONFIDENCE_THRESHOLD: f64 = 0.45;

/// Result of synchronous keystroke evaluation before or during agent promotion (`SPEC-007-R1`, `SPEC-007-R2`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum LauncherDecision {
    /// Deterministic fast-path hits matched the query.
    DeterministicResults {
        /// Ranked search matches.
        matches: Vec<LauncherHit>,
        /// Normalized top match confidence in `0.0..=1.0`.
        top_confidence: f64,
        /// Optional host projection computed after source filtering and usage enrichment.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        view: Option<crate::launcher_view::LauncherSearchView>,
    },
    /// Launcher promoted the query into the AI Agent flow.
    PromoteToAgent {
        /// Trigger reason for promotion.
        reason: PromotionReason,
        /// Normalized query passed to the agent.
        query: String,
    },
}

/// Reason a launcher query promoted from fast-path search to the AI Agent (`SPEC-007-R2`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum PromotionReason {
    /// User pressed `Tab` explicitly.
    TabPressed,
    /// Query began with `@` mention syntax.
    AtMentionPrefix,
    /// Deterministic search confidence fell below [`DETERMINISTIC_CONFIDENCE_THRESHOLD`].
    LowDeterministicConfidence,
}

/// Enriched launcher search match returned to the Svelte shell (`SPEC-007-R1`, `SPEC-017-R3`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct LauncherHit {
    /// Target feature identifier within the plugin or app catalog.
    pub feature_code: String,
    /// Owning plugin or catalog identifier.
    pub plugin_id: String,
    /// Primary human-readable label for display.
    pub label: String,
    /// Optional display-label keys for secondary attachment filtering.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label_pinyin: Option<LabelPinyin>,
    /// Owning plugin or application display name.
    pub plugin_name: String,
    /// Concise feature description for secondary row text.
    pub description: String,
    /// Optional resolved icon (`data:` URI or URL).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    /// Dispatch kind hint (`"app"`, `"plugin"`, `"list"`, `"wasm"`, `"macro"`, `"feature"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    /// Deterministic/fuzzy relevance score.
    pub score: i32,
    /// Match category (`"exact"`, `"prefix"`, `"pinyin"`, `"regex"`, `"over"`, `"contains"`, `"fuzzy"`, `"files"`, `"img"`).
    pub match_type: String,
    /// Exact declaration for a fixed-text match in the current index.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text_rule: Option<FixedTextRuleRef>,
    /// Normalized confidence in `0.0..=1.0`.
    pub confidence: f64,
    /// Human-readable explanation / subtitle matching `FeatureEntry::explain`.
    pub explain: String,
    /// `Some(bool)` only when a pure-color monochrome icon needs light/dark inversion per ZTools
    /// `imageAnalysis.ts`; `None` for full-color icons and `system-apps` `.app` icons.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon_is_dark: Option<bool>,
    /// Local `.app` bundle or plugin root directory path eligible for `打开文件位置`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_path: Option<String>,
    /// `Some(true)` if pinned in `已固定`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub is_pinned: Option<bool>,
    /// `Some(true)` if pinned in `匹配推荐`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub is_recommendation_pinned: Option<bool>,
    /// Persisted host launch count.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub use_count: Option<u64>,
}

impl LauncherHit {
    /// Creates a new [`LauncherHit`] with required identity/scoring fields and `None` optional metadata.
    #[must_use]
    pub fn new(
        feature_code: impl Into<String>,
        plugin_id: impl Into<String>,
        label: impl Into<String>,
        score: i32,
        match_type: impl Into<String>,
    ) -> Self {
        let plugin_id = plugin_id.into();
        let confidence = (f64::from(score) / 100.0).clamp(0.0, 1.0);
        Self {
            feature_code: feature_code.into(),
            plugin_id: plugin_id.clone(),
            label: label.into(),
            label_pinyin: None,
            plugin_name: plugin_id,
            description: String::new(),
            icon: None,
            kind: None,
            score,
            match_type: match_type.into(),
            text_rule: None,
            confidence,
            explain: String::new(),
            icon_is_dark: None,
            target_path: None,
            is_pinned: None,
            is_recommendation_pinned: None,
            use_count: None,
        }
    }

    /// Sets the owning plugin or catalog display name.
    #[must_use]
    pub fn with_plugin_name(mut self, plugin_name: impl Into<String>) -> Self {
        self.plugin_name = plugin_name.into();
        self
    }

    /// Sets the secondary description text.
    #[must_use]
    pub fn with_description(mut self, description: impl Into<String>) -> Self {
        self.description = description.into();
        self
    }

    /// Sets the optional icon URI.
    #[must_use]
    pub fn with_icon(mut self, icon: Option<String>) -> Self {
        self.icon = icon;
        self
    }

    /// Sets the optional launcher dispatch kind (`"app"`, `"plugin"`, `"list"`, `"wasm"`, `"macro"`).
    #[must_use]
    pub fn with_kind(mut self, kind: Option<String>) -> Self {
        self.kind = kind;
        self
    }

    /// Overrides the normalized confidence score in `0.0..=1.0`.
    #[must_use]
    pub const fn with_confidence(mut self, confidence: f64) -> Self {
        self.confidence = confidence;
        self
    }

    /// Sets the explanation / subtitle string.
    #[must_use]
    pub fn with_explain(mut self, explain: impl Into<String>) -> Self {
        self.explain = explain.into();
        self
    }

    /// Sets the canonical local target path for `打开文件位置`.
    #[must_use]
    pub fn with_target_path(mut self, target_path: Option<String>) -> Self {
        self.target_path = target_path;
        self
    }

    /// Constructs an enriched [`LauncherHit`] using metadata retained in `index`.
    #[must_use]
    pub fn from_match_with_index(m: MatchResult, index: &FeatureSearchIndex) -> Self {
        let meta = index.feature_meta_for_match(&m);
        Self::from_match_with_metadata(m, meta)
    }

    /// Constructs a hit from metadata already resolved by the matcher.
    #[must_use]
    pub fn from_match_with_metadata(m: MatchResult, meta: Option<FeatureMeta>) -> Self {
        let confidence = (f64::from(m.score) / 100.0).clamp(0.0, 1.0);
        let kind = infer_hit_kind(&m.plugin_id, &m.feature_code);
        let (label, plugin_name, icon, explain) = match meta {
            Some(meta) => (meta.label, meta.plugin_name, meta.icon, meta.explain),
            None => (
                m.feature_code.clone(),
                m.plugin_id.clone(),
                None,
                String::new(),
            ),
        };
        Self {
            feature_code: m.feature_code,
            plugin_id: m.plugin_id,
            label,
            label_pinyin: None,
            plugin_name,
            description: explain.clone(),
            icon,
            kind,
            score: m.score,
            match_type: m.match_type.to_string(),
            text_rule: None,
            confidence,
            explain,
            icon_is_dark: None,
            target_path: None,
            is_pinned: None,
            is_recommendation_pinned: None,
            use_count: None,
        }
    }
}

fn infer_hit_kind(plugin_id: &str, feature_code: &str) -> Option<String> {
    if plugin_id == "system-apps" || feature_code.starts_with("app:") {
        Some("app".to_string())
    } else if plugin_id == "aitools-macros" || feature_code.starts_with("macro:") {
        Some("macro".to_string())
    } else {
        None
    }
}

impl From<MatchResult> for LauncherHit {
    fn from(m: MatchResult) -> Self {
        let confidence = (f64::from(m.score) / 100.0).clamp(0.0, 1.0);
        let kind = infer_hit_kind(&m.plugin_id, &m.feature_code);
        Self {
            label: m.feature_code.clone(),
            label_pinyin: None,
            plugin_name: m.plugin_id.clone(),
            description: String::new(),
            icon: None,
            kind,
            feature_code: m.feature_code,
            plugin_id: m.plugin_id,
            score: m.score,
            match_type: m.match_type.to_string(),
            text_rule: None,
            confidence,
            explain: String::new(),
            icon_is_dark: None,
            target_path: None,
            is_pinned: None,
            is_recommendation_pinned: None,
            use_count: None,
        }
    }
}

/// Evaluates user keystrokes synchronously first (`SPEC-007-R1`), and promotes to
/// an Agent session when `tab_pressed`, `@` prefix, or confidence < `0.45` (`SPEC-007-R2`).
///
/// # Errors
///
/// Returns [`aitools_core::AitoolsError::BudgetExceeded`] if searching `index` exceeds
/// `SPEC-005` query or regex budgets.
///
/// # Examples
///
/// ```
/// use aitools_ai::launcher::{build_index, evaluate_launcher_input, LauncherDecision};
/// use aitools_core::{Cmd, FeatureEntry};
///
/// let index = build_index(&[FeatureEntry {
///     code: "calc".into(),
///     plugin_id: "builtin-calc".into(),
///     plugin_name: "Calculator".into(),
///     label: "Calculator".into(),
///     icon: None,
///     explain: "Evaluate math".into(),
///     cmds: vec![Cmd::Text("calculator".into())],
///     main_push: false,
///     priority: 10,
/// }])
/// .unwrap();
///
/// let decision = evaluate_launcher_input(&index, "calculator", false, false).unwrap();
/// assert!(matches!(decision, LauncherDecision::DeterministicResults { .. }));
/// ```
pub fn evaluate_launcher_input(
    index: &FeatureSearchIndex,
    input: &str,
    tab_pressed: bool,
    submitted: bool,
) -> aitools_core::Result<LauncherDecision> {
    let trimmed = input.trim();
    if tab_pressed {
        return Ok(LauncherDecision::PromoteToAgent {
            reason: PromotionReason::TabPressed,
            query: trimmed.to_string(),
        });
    }

    let raw_matches = index.search_checked(trimmed)?;
    let hits: Vec<LauncherHit> = raw_matches
        .into_iter()
        .map(|m| LauncherHit::from_match_with_index(m, index))
        .collect();
    let top_confidence = hits.first().map_or(0.0, |h| h.confidence);

    if submitted {
        if trimmed.starts_with('@') {
            return Ok(LauncherDecision::PromoteToAgent {
                reason: PromotionReason::AtMentionPrefix,
                query: trimmed.to_string(),
            });
        }
        if top_confidence < DETERMINISTIC_CONFIDENCE_THRESHOLD {
            return Ok(LauncherDecision::PromoteToAgent {
                reason: PromotionReason::LowDeterministicConfidence,
                query: trimmed.to_string(),
            });
        }
    }

    Ok(LauncherDecision::DeterministicResults {
        matches: hits,
        top_confidence,
        view: None,
    })
}

/// Builds a [`FeatureSearchIndex`] for the launcher decision engine.
///
/// # Errors
///
/// Returns [`aitools_core::AitoolsError::BudgetExceeded`] if indexing `features` exceeds
/// `SPEC-005` regex or memory budgets.
pub fn build_index(features: &[FeatureEntry]) -> aitools_core::Result<FeatureSearchIndex> {
    FeatureSearchIndex::try_build(features)
}

#[cfg(test)]
mod tests {
    use super::*;
    use aitools_core::Cmd;

    fn sample_features() -> Vec<FeatureEntry> {
        vec![FeatureEntry {
            code: "calc".into(),
            plugin_id: "builtin-calc".into(),
            plugin_name: "Calculator".into(),
            label: "Calculator".into(),
            icon: None,
            explain: "Evaluate math expressions".into(),
            cmds: vec![Cmd::Text("calculator".into())],
            main_push: false,
            priority: 10,
        }]
    }

    #[test]
    fn spec_007_r1_and_r2_fast_path_and_agent_promotion() {
        let index = build_index(&sample_features()).unwrap();

        // Keystroke renders deterministic fast path immediately with enriched metadata.
        let fast = evaluate_launcher_input(&index, "calc", false, false).unwrap();
        match &fast {
            LauncherDecision::DeterministicResults {
                matches,
                top_confidence,
                ..
            } => {
                assert!(*top_confidence >= 0.9);
                assert_eq!(matches[0].label, "Calculator");
                assert_eq!(matches[0].plugin_name, "Calculator");
                assert_eq!(matches[0].explain, "Evaluate math expressions");
                assert_eq!(matches[0].description, "Evaluate math expressions");
            }
            LauncherDecision::PromoteToAgent { .. } => panic!("expected deterministic results"),
        }

        // Tab promotes immediately.
        let tab = evaluate_launcher_input(&index, "calc", true, false).unwrap();
        assert!(matches!(
            tab,
            LauncherDecision::PromoteToAgent {
                reason: PromotionReason::TabPressed,
                ..
            }
        ));

        // Submitting @mention or low-confidence query promotes to Agent.
        let at = evaluate_launcher_input(&index, "@files find pdfs", false, true).unwrap();
        assert!(matches!(
            at,
            LauncherDecision::PromoteToAgent {
                reason: PromotionReason::AtMentionPrefix,
                ..
            }
        ));

        let low =
            evaluate_launcher_input(&index, "summarize my desktop files", false, true).unwrap();
        assert!(matches!(
            low,
            LauncherDecision::PromoteToAgent {
                reason: PromotionReason::LowDeterministicConfidence,
                ..
            }
        ));
    }

    #[test]
    fn launcher_hit_wire_optional_fields_skip_when_none_and_roundtrip_when_set() {
        let index = build_index(&sample_features()).unwrap();
        let fast = evaluate_launcher_input(&index, "calc", false, false).unwrap();
        let LauncherDecision::DeterministicResults { mut matches, .. } = fast else {
            panic!("expected deterministic hit");
        };
        let mut hit = matches.remove(0);

        let minimal_json = serde_json::to_value(&hit).unwrap();
        for omitted in [
            "icon_is_dark",
            "target_path",
            "is_pinned",
            "is_recommendation_pinned",
            "use_count",
        ] {
            assert!(
                minimal_json.get(omitted).is_none(),
                "{omitted} must be omitted when None"
            );
        }

        hit.icon_is_dark = Some(true);
        hit.target_path = Some("/Applications/Calculator.app".into());
        hit.is_pinned = Some(true);
        hit.is_recommendation_pinned = Some(true);
        hit.use_count = Some(7);

        let full_json = serde_json::to_value(&hit).unwrap();
        assert_eq!(full_json["icon_is_dark"], serde_json::json!(true));
        assert_eq!(
            full_json["target_path"],
            serde_json::json!("/Applications/Calculator.app")
        );
        assert_eq!(full_json["is_pinned"], serde_json::json!(true));
        assert_eq!(
            full_json["is_recommendation_pinned"],
            serde_json::json!(true)
        );
        assert_eq!(full_json["use_count"], serde_json::json!(7));

        let roundtrip: LauncherHit = serde_json::from_value(full_json).unwrap();
        assert_eq!(roundtrip, hit);
    }
}
