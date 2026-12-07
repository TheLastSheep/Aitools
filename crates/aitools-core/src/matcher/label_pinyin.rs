//! Pinyin keys for the display label of a matched attachment command.

use pinyin::ToPinyin;
use serde::{Deserialize, Serialize};

use super::{to_pinyin_full_lower, to_pinyin_initials};

/// Transliteration keys used to filter an already matched command title.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LabelPinyin {
    /// Spaceless lowercase label with each supported syllable spelled out.
    pub full: String,
    /// Spaceless lowercase label with the first letter of each supported syllable.
    pub initials: String,
}

impl LabelPinyin {
    /// Derives keys when the displayed label contains a character with a Pinyin reading.
    #[must_use]
    pub fn from_label(label: &str) -> Option<Self> {
        if label.is_ascii() || !label.chars().any(|ch| ch.to_pinyin().is_some()) {
            return None;
        }

        let mut full = to_pinyin_full_lower(label);
        full.retain(|ch| !ch.is_whitespace());
        let mut initials = to_pinyin_initials(label).to_lowercase();
        initials.retain(|ch| !ch.is_whitespace());
        Some(Self { full, initials })
    }
}
