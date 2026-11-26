//! Per-editor committed text received before the disposable field is ready.

use anyhow::{bail, ensure};
use serde::Deserialize;

const MAX_SEED_BYTES: usize = 1024;

#[derive(Deserialize)]
#[serde(tag = "event", rename_all = "snake_case", deny_unknown_fields)]
enum Step {
    Commit { text: String },
    Seal,
    Cancel,
}

pub enum Handoff {
    Prepared(String),
    Cancelled,
}

pub fn collect(
    mut next: impl FnMut() -> anyhow::Result<Option<Vec<u8>>>,
) -> anyhow::Result<Handoff> {
    let mut seed = String::new();
    while let Some(frame) = next()? {
        let step = match serde_json::from_slice(&frame) {
            Ok(step) => step,
            Err(_) => bail!("invalid editor handoff frame"),
        };
        match step {
            Step::Commit { text } => {
                ensure!(
                    !text.is_empty() && !text.chars().any(char::is_control),
                    "invalid committed text"
                );
                ensure!(
                    text.len() <= MAX_SEED_BYTES - seed.len(),
                    "editor handoff exceeded the text budget"
                );
                seed.push_str(&text);
            }
            Step::Seal => return Ok(Handoff::Prepared(seed)),
            Step::Cancel => return Ok(Handoff::Cancelled),
        }
    }
    Ok(Handoff::Cancelled)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn commands(frames: &[&str]) -> anyhow::Result<Handoff> {
        let mut iter = frames.iter();
        collect(|| Ok(iter.next().map(|frame| frame.as_bytes().to_vec())))
    }

    #[test]
    fn spec_000_handoff_preserves_committed_unicode_order() {
        let result = commands(&[
            r#"{"event":"commit","text":"格"}"#,
            r#"{"event":"commit","text":"式化"}"#,
            r#"{"event":"seal"}"#,
        ])
        .unwrap();
        assert!(matches!(result, Handoff::Prepared(seed) if seed == "格式化"));
    }

    #[test]
    fn spec_000_handoff_drops_unsealed_text_on_cancel_or_eof() {
        let input = r#"{"event":"commit","text":"discard"}"#;
        assert!(matches!(commands(&[input]).unwrap(), Handoff::Cancelled));
        assert!(matches!(
            commands(&[input, r#"{"event":"cancel"}"#]).unwrap(),
            Handoff::Cancelled
        ));
        assert!(
            matches!(commands(&[r#"{"event":"seal"}"#]).unwrap(), Handoff::Prepared(seed) if seed.is_empty())
        );
    }

    #[test]
    fn spec_000_handoff_rejects_unknown_fields_controls_and_byte_overflow() {
        for invalid in [
            r#"{"event":"commit","text":"","extra":true}"#,
            r#"{"event":"commit","text":""}"#,
            r#"{"event":"commit","text":"line\nbreak"}"#,
            r#"{"event":"key","text":"a"}"#,
        ] {
            assert!(commands(&[invalid]).is_err());
        }
        let full = serde_json::json!({"event":"commit", "text":"字".repeat(341)}).to_string();
        let more = r#"{"event":"commit","text":"字"}"#;
        assert!(commands(&[&full, more]).is_err());
    }
}
