//! Text payload matching reuses compiled rules while keeping discovery keywords separate.

use std::cmp::Reverse;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, Ordering};

use serde::{Deserialize, Serialize};

use crate::models::{Cmd, CmdType, FeatureEntry};

use super::index::{IndexedCmd, IndexedFeature};
use super::{FeatureMeta, FeatureSearchIndex, MatchResult, SCORE_OVER, SCORE_REGEX};

/// Identifies one command in the fixed-text search index that produced it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct FixedTextRuleRef {
    index_revision: u32,
    feature_index: usize,
    command_index: usize,
}

impl FixedTextRuleRef {
    /// Returns the command's zero-based position in its feature declaration.
    #[must_use]
    pub const fn command_index(self) -> usize {
        self.command_index
    }
}

/// A matched fixed-text command with its display metadata and launch reference.
pub struct FixedTextRuleMatch {
    /// The feature identity, rule type and match score.
    pub result: MatchResult,
    /// Display metadata using the matched command's label.
    pub metadata: FeatureMeta,
    /// Reference to the declaration that produced this result.
    pub rule: FixedTextRuleRef,
}

/// Issues a revision for a new index without recycling old references.
///
/// # Errors
/// Returns a budget error when all revision values have been issued.
pub(super) fn next_index_revision() -> crate::Result<u32> {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let mut current = NEXT.load(Ordering::Relaxed);
    loop {
        let next = current.checked_add(1).ok_or_else(|| {
            crate::AitoolsError::BudgetExceeded("Fixed text index revisions exhausted".into())
        })?;
        match NEXT.compare_exchange_weak(current, next, Ordering::Relaxed, Ordering::Relaxed) {
            Ok(_) => return Ok(next),
            Err(actual) => current = actual,
        }
    }
}

/// Indexes nonblank typed command labels by declaration position.
pub(super) fn indexed_labels(features: &[FeatureEntry]) -> HashMap<(usize, usize), Box<str>> {
    let mut labels = HashMap::new();
    for (feature_index, feature) in features.iter().enumerate() {
        for (rule_index, command) in feature.cmds.iter().enumerate() {
            let Cmd::Typed(rule) = command else { continue };
            if matches!(rule.type_, CmdType::Regex | CmdType::Over) {
                if let Some(label) = rule
                    .label
                    .as_deref()
                    .filter(|label| !label.trim().is_empty())
                {
                    labels.insert((feature_index, rule_index), Box::from(label));
                }
            }
        }
    }
    labels
}

struct FixedTextInput {
    regex_matches: Vec<bool>,
    utf16_len: usize,
}

impl FixedTextInput {
    fn score_rule(&self, rule: &IndexedCmd) -> Option<(i32, &'static str)> {
        let length = self.utf16_len;
        match rule {
            IndexedCmd::Regex {
                fixed_pattern: Some(pattern),
                min_length,
                ..
            } if length >= *min_length as usize && self.regex_matches[*pattern] => {
                Some((SCORE_REGEX, "regex"))
            }
            IndexedCmd::Over {
                min_length,
                max_length,
                ..
            } if length >= *min_length as usize && length <= *max_length as usize => {
                Some((SCORE_OVER, "over"))
            }
            _ => None,
        }
    }
}

struct MatchedRule<'a> {
    feature: &'a IndexedFeature,
    reference: FixedTextRuleRef,
    score: i32,
    match_type: &'static str,
}

impl MatchedRule<'_> {
    fn into_result(self) -> MatchResult {
        MatchResult {
            feature_code: self.feature.code.clone(),
            plugin_id: self.feature.plugin_id.clone(),
            score: self.score,
            match_type: self.match_type,
        }
    }
}

impl FeatureSearchIndex {
    /// Maximum accepted size of an attached text payload.
    pub const MAX_TEXT_CONTENT_BYTES: usize = 256 * 1024;

    /// ZTools fixed-text rules use JS UTF-16 length, regex flags, and an over upper bound.
    ///
    /// # Errors
    ///
    /// Returns [`crate::AitoolsError::BudgetExceeded`] if `text` exceeds [`Self::MAX_TEXT_CONTENT_BYTES`]
    /// or regex evaluation exceeds `SPEC-005` work budgets.
    pub fn search_text_content(&self, text: &str) -> crate::Result<Vec<MatchResult>> {
        Ok(self
            .fixed_text_matches(text, false)?
            .into_iter()
            .map(MatchedRule::into_result)
            .collect())
    }

    /// Returns each fixed-text match and the label of its winning rule.
    ///
    /// # Errors
    /// Returns the same input and work budget errors as [Self::search_text_content].
    pub fn search_text_content_with_labels(
        &self,
        text: &str,
    ) -> crate::Result<Vec<(MatchResult, Option<&str>)>> {
        Ok(self
            .fixed_text_matches(text, false)?
            .into_iter()
            .map(|hit| {
                let label = self.fixed_text_label(hit.reference);
                (hit.into_result(), label)
            })
            .collect())
    }

    /// Returns every matching fixed-text command for secondary filtering in the launcher.
    ///
    /// # Errors
    /// Returns the same input and work budget errors as [Self::search_text_content].
    pub fn search_text_content_rules(&self, text: &str) -> crate::Result<Vec<FixedTextRuleMatch>> {
        Ok(self
            .fixed_text_matches(text, true)?
            .into_iter()
            .map(|hit| {
                let rule = hit.reference;
                let label = self.fixed_text_label(rule).unwrap_or(&hit.feature.label);
                let metadata = hit.feature.metadata(label);
                FixedTextRuleMatch {
                    result: hit.into_result(),
                    metadata,
                    rule,
                }
            })
            .collect())
    }

    /// Resolves the action type if the referenced command in this snapshot still matches `text`.
    ///
    /// # Errors
    /// Returns the same input and work budget errors as [Self::search_text_content].
    pub fn match_fixed_text_rule(
        &self,
        reference: FixedTextRuleRef,
        plugin_id: &str,
        feature_code: &str,
        text: &str,
    ) -> crate::Result<Option<&'static str>> {
        if reference.index_revision != self.fixed_text_revision {
            return Ok(None);
        }
        let Some(command) = self
            .entries
            .get(reference.feature_index)
            .filter(|feature| feature.plugin_id == plugin_id && feature.code == feature_code)
            .and_then(|feature| feature.cmds.get(reference.command_index))
        else {
            return Ok(None);
        };
        Ok(self
            .fixed_text_input(text)?
            .and_then(|input| input.score_rule(command))
            .map(|(_, kind)| kind))
    }

    fn fixed_text_label(&self, rule: FixedTextRuleRef) -> Option<&str> {
        self.fixed_text_labels
            .get(&(rule.feature_index, rule.command_index))
            .map(Box::as_ref)
    }

    /// Builds the match input once for all typed text rules in the current request.
    ///
    /// # Errors
    /// Propagates input and compiled regex work budget errors.
    fn fixed_text_input(&self, text: &str) -> crate::Result<Option<FixedTextInput>> {
        validate_text_bytes(text)?;
        if text.is_empty() {
            return Ok(None);
        }
        let (regex_matches, metrics) = self.text_regex.matches_with_metrics(text)?;
        Ok(Some(FixedTextInput {
            regex_matches,
            utf16_len: metrics.utf16_len,
        }))
    }

    /// Scores the matching rules in feature order before applying the common ranking.
    ///
    /// # Errors
    /// Propagates errors from building the fixed-text match input.
    fn fixed_text_matches(
        &self,
        text: &str,
        all_rules: bool,
    ) -> crate::Result<Vec<MatchedRule<'_>>> {
        let Some(input) = self.fixed_text_input(text)? else {
            return Ok(Vec::new());
        };
        let mut scored = Vec::new();
        for (feature_index, feature) in self.entries.iter().enumerate() {
            let matches = feature
                .cmds
                .iter()
                .enumerate()
                .filter_map(|(command_index, command)| {
                    let (score, match_type) = input.score_rule(command)?;
                    Some(MatchedRule {
                        feature,
                        reference: FixedTextRuleRef {
                            index_revision: self.fixed_text_revision,
                            feature_index,
                            command_index,
                        },
                        score,
                        match_type,
                    })
                });
            if all_rules {
                scored.extend(matches);
            } else if let Some(best) = matches.min_by_key(|hit| Reverse(hit.score)) {
                scored.push(best);
            }
        }
        scored.sort_unstable_by(|a, b| {
            b.score
                .cmp(&a.score)
                .then_with(|| b.feature.priority.cmp(&a.feature.priority))
                .then_with(|| a.feature.code.cmp(&b.feature.code))
                .then_with(|| a.reference.feature_index.cmp(&b.reference.feature_index))
                .then_with(|| a.reference.command_index.cmp(&b.reference.command_index))
        });
        Ok(scored)
    }
}

/// Checks attached text size before constructing matcher input.
///
/// # Errors
/// Returns a budget error when the text exceeds the supported byte size.
pub(super) fn validate_text_bytes(text: &str) -> crate::Result<()> {
    if text.len() > FeatureSearchIndex::MAX_TEXT_CONTENT_BYTES {
        return Err(crate::AitoolsError::BudgetExceeded(format!(
            "TEXT_INPUT_BUDGET: text exceeds {} UTF-8 bytes",
            FeatureSearchIndex::MAX_TEXT_CONTENT_BYTES
        )));
    }
    Ok(())
}
