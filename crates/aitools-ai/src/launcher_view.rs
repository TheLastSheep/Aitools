//! Pure ordinary-search view projection; no GUI state or additional IPC (`SPEC-017-R3i`).
use crate::launcher::LauncherHit;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

/// Indices into the exact ranked `matches` returned with this view.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LauncherSearchView {
    /// Original query; prevents reusing a projection for another input.
    pub query: String,
    /// Ordinary command results in aggregate order.
    pub best_search_results: Vec<usize>,
    /// Regex, image and file results in aggregate order.
    pub best_matches: Vec<usize>,
    /// Over recommendations in aggregate order.
    pub recommendations: Vec<usize>,
    /// Deduplicated indices in stable list-view order.
    pub list: Vec<usize>,
}

/// Mirrors the ordinary-search renderer policy after host ranking and availability checks.
///
/// Deduplication retains the first hit before sorting. Attachment filtering intentionally
/// remains outside this projection until its local-input lifecycle is migrated separately.
#[must_use]
pub fn project_search_view(hits: &[LauncherHit], query: &str) -> LauncherSearchView {
    let mut view = LauncherSearchView {
        query: query.to_owned(),
        best_search_results: Vec::new(),
        best_matches: Vec::new(),
        recommendations: Vec::new(),
        list: Vec::new(),
    };
    let mut seen = HashSet::new();
    for (index, hit) in hits.iter().enumerate() {
        match hit.match_type.to_lowercase().as_str() {
            "regex" | "img" | "files" => view.best_matches.push(index),
            "over" => view.recommendations.push(index),
            _ => view.best_search_results.push(index),
        }
        let key = if hit.kind.as_deref() == Some("app") {
            format!(
                "app:{}:{}",
                hit.label,
                hit.target_path.as_deref().unwrap_or(&hit.feature_code)
            )
        } else {
            format!("{}:{}", hit.plugin_id, hit.feature_code)
        };
        if seen.insert(key) {
            view.list.push(index);
        }
    }
    let query = query.trim_matches(js_whitespace).to_lowercase();
    if !query.is_empty() {
        // Normalize once per retained result, not for every comparator invocation.
        let mut ranked: Vec<_> = view
            .list
            .iter()
            .map(|&index| {
                let hit = &hits[index];
                let name = if hit.label.is_empty() {
                    &hit.feature_code
                } else {
                    &hit.label
                }
                .to_lowercase();
                (
                    index,
                    (
                        name == query,
                        name.starts_with(&query),
                        hit.kind.as_deref() == Some("app"),
                        hit.use_count.unwrap_or(0),
                        hit.score,
                    ),
                )
            })
            .collect();
        ranked.sort_by_key(|a| std::cmp::Reverse(a.1));
        view.list = ranked.into_iter().map(|(index, _)| index).collect();
    }
    view
}

// ECMAScript WhiteSpace + LineTerminator. Rust `trim()` additionally strips U+0085
// and does not strip U+FEFF, so using it would change existing query semantics.
fn js_whitespace(c: char) -> bool {
    matches!(c, '\u{0009}'..='\u{000d}' | '\u{0020}' | '\u{00a0}' | '\u{1680}' |
        '\u{2000}'..='\u{200a}' | '\u{2028}' | '\u{2029}' | '\u{202f}' | '\u{205f}' |
        '\u{3000}' | '\u{feff}')
}
