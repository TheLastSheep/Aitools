//! Deterministic matching for actions that must resolve to a literal alias.

use std::cmp::Reverse;

use super::index::IndexedCmd;
use super::{
    match_precomputed_pinyin, text_content, to_pinyin_full_lower, to_pinyin_initials_lower,
    FeatureSearchIndex, SCORE_CONTAINS, SCORE_EXACT, SCORE_PINYIN, SCORE_PREFIX,
};

#[derive(Debug, Clone)]
pub(super) struct LiteralAlias {
    pub(super) lower: String,
    original: Option<Box<str>>,
    pinyin_initials: Option<String>,
    pinyin_full: Option<String>,
}

impl LiteralAlias {
    pub(super) fn new(text: &str) -> Self {
        let ascii = text.is_ascii();
        let lower = if ascii {
            text.to_ascii_lowercase()
        } else {
            text.to_lowercase()
        };
        let (pinyin_initials, pinyin_full) =
            if !ascii && text.chars().any(|c| !c.is_ascii() && c.is_alphabetic()) {
                (
                    Some(to_pinyin_initials_lower(text)),
                    Some(to_pinyin_full_lower(text)),
                )
            } else {
                (None, None)
            };
        Self {
            original: (text != lower).then(|| text.into()),
            lower,
            pinyin_initials,
            pinyin_full,
        }
    }

    pub(super) fn classify(&self, query_lower: &str) -> Option<(i32, &'static str)> {
        if self.lower == query_lower {
            Some((SCORE_EXACT, "exact"))
        } else if self.lower.starts_with(query_lower) {
            Some((SCORE_PREFIX, "prefix"))
        } else if match_precomputed_pinyin(
            self.pinyin_initials.as_deref(),
            self.pinyin_full.as_deref(),
            query_lower,
        ) {
            Some((SCORE_PINYIN, "pinyin"))
        } else if self.lower.contains(query_lower) {
            Some((SCORE_CONTAINS, "contains"))
        } else {
            None
        }
    }

    fn original(&self) -> &str {
        self.original.as_deref().unwrap_or(&self.lower)
    }
}

/// A feature matched by an actual indexed literal command, not its display label.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LiteralAliasHit<'a> {
    pub plugin_id: &'a str,
    pub feature_code: &'a str,
    pub label: &'a str,
    pub alias: &'a str,
}

impl FeatureSearchIndex {
    /// Finds deterministic literal command completions without evaluating typed or fuzzy rules.
    /// The caller decides which indexed features may be presented and validates their current
    /// manifests at dispatch; a general-purpose catalog may include synthesized aliases.
    ///
    /// # Errors
    /// Returns a budget error for over-limit query text.
    pub fn search_literal_aliases(
        &self,
        query: &str,
        accepts: impl Fn(&str, &str) -> bool,
    ) -> crate::Result<Vec<LiteralAliasHit<'_>>> {
        text_content::validate_text_bytes(query)?;
        if query.is_empty() {
            return Ok(Vec::new());
        }
        let lower = if query.is_ascii() {
            query.to_ascii_lowercase()
        } else {
            query.to_lowercase()
        };
        let mut matches: Vec<_> = self
            .entries
            .iter()
            .filter(|feature| accepts(&feature.plugin_id, &feature.code))
            .filter_map(|feature| {
                let (score, _, alias) = feature
                    .cmds
                    .iter()
                    .enumerate()
                    .filter_map(|(order, cmd)| {
                        let IndexedCmd::Text(alias) = cmd else {
                            return None;
                        };
                        let (score, _) = alias.classify(&lower)?;
                        Some((score, Reverse(order), alias.original()))
                    })
                    .max_by_key(|&(score, order, _)| (score, order))?;
                Some((
                    Reverse(score),
                    Reverse(feature.priority),
                    LiteralAliasHit {
                        plugin_id: &feature.plugin_id,
                        feature_code: &feature.code,
                        label: &feature.label,
                        alias,
                    },
                ))
            })
            .collect();
        matches.sort_unstable_by_key(|&(score, priority, hit)| {
            (score, priority, hit.feature_code, hit.plugin_id)
        });
        Ok(matches.into_iter().map(|(_, _, hit)| hit).collect())
    }
}

#[cfg(test)]
mod tests {
    use crate::{Cmd, FeatureEntry};

    use super::*;

    fn entry(code: &str, cmds: Vec<Cmd>) -> FeatureEntry {
        FeatureEntry {
            code: code.into(),
            plugin_id: "test-plugin".into(),
            plugin_name: "Test Plugin".into(),
            label: "Label Only".into(),
            icon: None,
            explain: String::new(),
            cmds,
            main_push: false,
            priority: 10,
        }
    }

    #[test]
    fn spec_005_r2a_literal_completion_uses_only_indexed_aliases() {
        let index = FeatureSearchIndex::build(&[
            entry("exact", vec![Cmd::Text("Clip".into())]),
            entry(
                "multi",
                vec![
                    Cmd::Text("Clipboard Tools".into()),
                    Cmd::Text("Clipboard Backup".into()),
                    Cmd::Text("剪贴板".into()),
                    serde_json::from_str(r#"{"type":"over","label":"Any text"}"#).unwrap(),
                ],
            ),
            entry(
                "regex",
                vec![serde_json::from_str(r#"{"type":"regex","match":"/clip/i"}"#).unwrap()],
            ),
        ]);
        for (query, expected) in [
            ("CLIP", vec!["Clip", "Clipboard Tools"]),
            ("board", vec!["Clipboard Tools"]),
            ("jtb", vec!["剪贴板"]),
            ("jiantieban", vec!["剪贴板"]),
            ("Label Only", vec![]),
            ("cptls", vec![]),
            ("", vec![]),
        ] {
            let hits = index.search_literal_aliases(query, |_, _| true).unwrap();
            assert_eq!(
                hits.iter().map(|hit| hit.alias).collect::<Vec<_>>(),
                expected,
                "{query}"
            );
        }
        let hits = index
            .search_literal_aliases("clip", |_, code| code == "multi")
            .unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].feature_code, "multi");
    }
}
