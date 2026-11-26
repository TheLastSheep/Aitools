//! Validates zero-query JSON candidates without retaining their contents.

use std::fmt;

use serde::de::{MapAccess, SeqAccess, Visitor};
use serde::{Deserialize, Deserializer};

pub(super) fn is_json_container(text: &str) -> bool {
    if !((text.starts_with('{') && text.ends_with('}'))
        || (text.starts_with('[') && text.ends_with(']')))
    {
        return false;
    }
    // Workspace dependencies can enable Serde's private wrapper handling on Value.
    // A wrapper key starts with '$', which may also be encoded as an escape.
    let bytes = text.as_bytes();
    if bytes.contains(&b'$') || bytes.contains(&b'\\') {
        return serde_json::from_str::<serde_json::Value>(text).is_ok();
    }
    serde_json::from_str::<Validate>(text).is_ok()
}

struct Validate;

impl<'de> Deserialize<'de> for Validate {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_any(Self)
    }
}

impl<'de> Visitor<'de> for Validate {
    type Value = Self;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("a valid JSON value")
    }

    fn visit_unit<E>(self) -> Result<Self, E> {
        Ok(self)
    }

    fn visit_bool<E>(self, _: bool) -> Result<Self, E> {
        Ok(self)
    }

    fn visit_i64<E>(self, _: i64) -> Result<Self, E> {
        Ok(self)
    }

    fn visit_u64<E>(self, _: u64) -> Result<Self, E> {
        Ok(self)
    }

    fn visit_f64<E>(self, _: f64) -> Result<Self, E> {
        Ok(self)
    }

    fn visit_str<E>(self, _: &str) -> Result<Self, E> {
        Ok(self)
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self, A::Error> {
        while seq.next_element::<Self>()?.is_some() {}
        Ok(self)
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self, A::Error> {
        while map.next_entry::<Self, Self>()?.is_some() {}
        Ok(self)
    }
}

#[cfg(test)]
mod tests {
    use super::super::{suggest_zero_query_actions, ContentSignature, ContextEnvelope};
    use super::is_json_container;

    #[test]
    fn spec_011_r2a_json_validation_matches_value_deserialization() {
        let cases = [
            "{}",
            "[]",
            "{\"x\":1,\"x\":2}",
            r#"{"格式":["你好",true,false,null,-1,1.25,6e-2,{"子":"值"}]}"#,
            "[18446744073709551615,-9223372036854775808]",
            "[1e400]",
            "[01]",
            "[1,]",
            "{1:false}",
            "[1] [2]",
            "{\"x\":\"\u{0001}\"}",
            r#"["😀"]"#,
            r#"["\uD800"]"#,
            r#"{"\uD800":null}"#,
            r#"{"$serde_json::private::RawValue":"not json"}"#,
            r#"[{"$serde_json::private::RawValue":"not json"}]"#,
            r#"{"$serde_json::private::RawValue":"{\"ok\":true}"}"#,
            r#"{"$serde_json::private::Number":"1e400"}"#,
        ];
        for candidate in cases.iter().copied().map(str::to_owned).chain(
            [32, 126, 127, 128, 129, 256]
                .map(|depth| format!("{}0{}", "[".repeat(depth), "]".repeat(depth))),
        ) {
            assert_eq!(
                is_json_container(&candidate),
                serde_json::from_str::<serde_json::Value>(&candidate).is_ok(),
                "{candidate}"
            );
        }
    }

    #[test]
    fn spec_011_r2a_wake_suggestions_preserve_priority_and_fallback() {
        let mut context = ContextEnvelope {
            selected_text: Some(" {\"key\":true} \n".into()),
            clipboard_preview: Some("https://example.invalid".into()),
            ..Default::default()
        };
        let ids: Vec<_> = suggest_zero_query_actions(&context)
            .into_iter()
            .map(|action| action.id)
            .collect();
        assert_eq!(ids, ["json-format", "json-to-rust", "json-explain"]);
        context.selected_text = Some("[1e400]".into());
        assert_eq!(context.classify(), ContentSignature::PlainText);
        context.selected_text = Some("[ERROR[E]".into());
        assert_eq!(context.classify(), ContentSignature::StackTrace);
        context.selected_text = Some("42".into());
        assert_eq!(context.classify(), ContentSignature::PlainText);
        context.selected_text = Some("  ".into());
        assert_eq!(context.classify(), ContentSignature::Url);
    }
}
