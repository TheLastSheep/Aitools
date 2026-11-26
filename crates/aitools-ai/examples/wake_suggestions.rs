//! Release CPU diagnostic for synthetic wake context; never reads the OS clipboard.

use std::hint::black_box;
use std::time::Instant;

use aitools_ai::context_fusion::{suggest_zero_query_actions, ContextEnvelope};

const SAMPLES: usize = 512;

fn main() {
    let object = format!(
        "{{{}}}",
        (0..3855)
            .map(|index| format!(r#""key{index:04}":123456"#))
            .collect::<Vec<_>>()
            .join(",")
    );
    let mut invalid = object.clone();
    invalid.replace_range(invalid.len() - 2..invalid.len() - 1, "x");
    let cases = [
        ("empty", None, "empty-clipboard"),
        (
            "short_text",
            Some("Synthetic fixture".to_owned()),
            "text-translate",
        ),
        ("wide_object", Some(object), "json-format"),
        ("late_invalid", Some(invalid), "text-translate"),
        ("large_text", Some("X".repeat(65_536)), "text-translate"),
    ];

    for (label, selected_text, expected) in cases {
        let bytes = selected_text.as_ref().map_or(0, String::len);
        assert!(bytes <= 65_536);
        let envelope = ContextEnvelope {
            selected_text,
            ..Default::default()
        };
        assert_eq!(suggest_zero_query_actions(&envelope)[0].id, expected);
        let mut samples = [0; SAMPLES];
        for sample in &mut samples {
            let start = Instant::now();
            drop(black_box(suggest_zero_query_actions(black_box(&envelope))));
            *sample = start.elapsed().as_nanos();
        }
        samples.sort_unstable();
        println!(
            "{label} bytes={bytes} samples={SAMPLES} p50_ns={} p99_ns={}",
            samples[SAMPLES / 2 - 1],
            samples[(SAMPLES * 99).div_ceil(100) - 1]
        );
    }
}
