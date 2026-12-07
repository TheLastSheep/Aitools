//! Zero-allocation hybrid search, 20,902+ CJK Pinyin, cached JS regex, and typed parity matcher (`SPEC-005`).

use pinyin::ToPinyin;

use crate::models::FeatureEntry;

pub const SCORE_EXACT: i32 = 100;
pub const SCORE_PREFIX: i32 = 90;
pub const SCORE_REGEX: i32 = 80;
pub const SCORE_IMG: i32 = 75;
pub const SCORE_FILES: i32 = 70;
pub const SCORE_OVER: i32 = 60;
pub const SCORE_CONTAINS: i32 = 50;
pub const SCORE_PINYIN: i32 = 30;
pub const SCORE_FUZZY: i32 = 20;

mod index;
mod js_regex_digits;
mod label_pinyin;
mod literal_alias;
mod media_content;
mod media_regex;
mod text_content;
mod typed_text_bank_key;
mod typed_text_metrics;
mod typed_text_pattern;
mod typed_text_prepare;
mod typed_text_regex;

pub use index::{FeatureMeta, FeatureSearchIndex};
pub use label_pinyin::LabelPinyin;
pub use literal_alias::LiteralAliasHit;
pub use media_content::{
    validate_files, MediaFile, MAX_MEDIA_FILES, MAX_MEDIA_PATH_BYTES, MAX_MEDIA_PATH_TOTAL_BYTES,
    MAX_MEDIA_RULE_NAME_BYTES, MAX_MEDIA_RULE_NAME_WORK,
};
pub use text_content::{FixedTextRuleMatch, FixedTextRuleRef};
pub use typed_text_regex::MAX_TYPED_TEXT_REGEX_WORK;

/// Scored match returned by `FeatureSearchIndex`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MatchResult {
    pub feature_code: String,
    pub plugin_id: String,
    pub score: i32,
    pub match_type: &'static str,
}

/// Convenience one-shot search over features (repeated searches should reuse [`FeatureSearchIndex`]).
///
/// # Panics
///
/// Panics if building or searching the index exceeds `SPEC-005` memory or CPU budgets;
/// use [`search_all_checked`] for untrusted catalogs.
pub fn search_all(features: &[FeatureEntry], query: &str) -> Vec<MatchResult> {
    search_all_checked(features, query)
        .expect("search_all budget exceeded; use search_all_checked for untrusted catalogs")
}

/// Fallible one-shot search enforcing `SPEC-005` memory and CPU budgets.
///
/// # Errors
///
/// Returns [`crate::AitoolsError::BudgetExceeded`] if feature indexing or query matching exceeds
/// `SPEC-005` CPU or memory budgets.
pub fn search_all_checked(
    features: &[FeatureEntry],
    query: &str,
) -> crate::Result<Vec<MatchResult>> {
    FeatureSearchIndex::try_build(features)?.search_checked(query)
}

#[inline]
pub(crate) fn match_precomputed_pinyin(
    initials: Option<&str>,
    full_pinyin: Option<&str>,
    query_lower: &str,
) -> bool {
    if let Some(init) = initials {
        if init.starts_with(query_lower) {
            return true;
        }
    }
    if query_lower.len() >= 2 {
        if let Some(full) = full_pinyin {
            if full.starts_with(query_lower) {
                return true;
            }
        }
    }
    false
}

/// Converts Chinese characters to Pinyin initials (`"剪贴板"` -> `"jtb"`).
pub fn to_pinyin_initials(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if c.is_ascii() {
            out.push(c);
        } else {
            out.push(pinyin_initial_from_char(c));
        }
    }
    out
}

/// Converts Chinese characters to full toneless Pinyin (`"剪贴板"` -> `"jiantieban"`).
pub fn to_pinyin_full(text: &str) -> String {
    let mut out = String::with_capacity(text.len() * 2);
    for c in text.chars() {
        if c.is_ascii() {
            out.push(c);
        } else if let Some(py) = c.to_pinyin() {
            out.push_str(py.plain());
        } else {
            out.push(c);
        }
    }
    out
}

pub(crate) fn to_pinyin_initials_lower(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if c.is_ascii() {
            out.push(c.to_ascii_lowercase());
        } else {
            out.push(pinyin_initial_from_char(c).to_ascii_lowercase());
        }
    }
    out
}

pub(crate) fn to_pinyin_full_lower(text: &str) -> String {
    let mut out = String::with_capacity(text.len() * 2);
    for c in text.chars() {
        if c.is_ascii() {
            out.push(c.to_ascii_lowercase());
        } else if let Some(py) = c.to_pinyin() {
            out.push_str(py.plain());
        } else {
            for lc in c.to_lowercase() {
                out.push(lc);
            }
        }
    }
    out
}

#[inline]
fn pinyin_initial_from_char(c: char) -> char {
    if let Some(py) = c.to_pinyin() {
        if let Some(first) = py.plain().chars().next() {
            return first;
        }
    }
    c
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spec_005_r1_pinyin_initials_and_full_coverage() {
        assert_eq!(to_pinyin_initials("你好"), "nh");
        assert_eq!(to_pinyin_initials("天气查询"), "tqcx");
        assert_eq!(to_pinyin_initials("剪贴板"), "jtb");
        assert_eq!(to_pinyin_full("剪贴板"), "jiantieban");
        assert_eq!(to_pinyin_initials("Paste剪切板"), "Pastejqb");
    }
}
