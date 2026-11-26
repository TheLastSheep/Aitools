//! `SPEC-003-R4` delivery targets and mobile entry validation.

use std::path::PathBuf;

use aitools_core::{validate_mobile_tool_id, ManifestV2, PluginTarget};

fn parse(extra: &str) -> Result<ManifestV2, serde_json::Error> {
    let raw = format!(
        r#"{{"id":"demo","name":"Demo","version":"1.0.0","runtime":"native-ui","main":"index.html"{extra}}}"#
    );
    serde_json::from_str(&raw)
}

#[test]
fn spec_003_r4_omitted_targets_default_to_desktop_only() {
    let manifest = parse("").expect("legacy-shaped v2 manifest parses");
    assert_eq!(manifest.targets, vec![PluginTarget::Desktop]);
    assert!(manifest.mobile_entry.is_none());
    assert!(manifest.supports_target(PluginTarget::Desktop));
    assert!(!manifest.supports_target(PluginTarget::Mobile));
    manifest.validate().expect("default targets are valid");
}

#[test]
fn spec_003_r4_mobile_target_requires_valid_host_tool_id() {
    let ok = parse(r#","targets":["desktop","mobile"],"mobile_entry":"app.tbox.json-jwt""#)
        .expect("parses");
    ok.validate()
        .expect("mobile target with host tool id is valid");
    assert!(ok.supports_target(PluginTarget::Mobile));

    let missing = parse(r#","targets":["mobile"]"#).expect("parses");
    assert!(missing.validate().is_err(), "mobile without mobile_entry");

    for bad in [
        "index.html",
        "https://cdn.example.com/tool.js",
        "app.tbox.",
        "app.tbox.Json",
        "app.tbox.json--jwt",
        "app.tbox.-json",
        "app.tbox.json/../x",
        "app.tbox.plugin.wasm",
    ] {
        assert!(validate_mobile_tool_id(bad).is_err(), "accepted {bad}");
    }
    let long = format!("app.tbox.{}", "a".repeat(65));
    assert!(
        validate_mobile_tool_id(&long).is_err(),
        "accepted 65-byte slug"
    );
    let max = format!("app.tbox.{}", "a".repeat(64));
    validate_mobile_tool_id(&max).expect("64-byte slug is allowed");
}

#[test]
fn spec_003_r4_rejects_empty_duplicate_unknown_and_dangling() {
    let empty = parse(r#","targets":[]"#).expect("parses");
    assert!(empty.validate().is_err(), "empty targets");

    let dup = parse(r#","targets":["desktop","desktop"]"#).expect("parses");
    assert!(dup.validate().is_err(), "duplicate targets");

    assert!(
        parse(r#","targets":["watch"]"#).is_err(),
        "unknown target parsed"
    );

    let dangling = parse(r#","mobile_entry":"app.tbox.convert""#).expect("parses");
    assert!(dangling.validate().is_err(), "mobile_entry without mobile");
}

#[test]
fn spec_003_r4_builtin_manifests_follow_spec_018_grading() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../plugins/builtin");
    let expected: [(&str, Option<&str>); 6] = [
        ("clipboard-history", Some("app.tbox.clipboard-history")),
        ("translation", Some("app.tbox.translation")),
        ("json-codec", Some("app.tbox.json-jwt")),
        ("timestamp-calc", Some("app.tbox.convert")),
        ("terminal-launchpad", None),
        ("dev-docs-reference", None),
    ];
    for (id, entry) in expected {
        let path = root.join(id).join("aitools.manifest.json");
        let raw = std::fs::read_to_string(&path).expect("built-in manifest readable");
        let manifest: ManifestV2 = serde_json::from_str(&raw).expect("built-in manifest parses");
        manifest.validate().expect("built-in manifest validates");
        assert_eq!(manifest.mobile_entry.as_deref(), entry, "{id} mobile_entry");
        assert_eq!(
            manifest.supports_target(PluginTarget::Mobile),
            entry.is_some(),
            "{id} grade"
        );
        assert!(
            manifest.supports_target(PluginTarget::Desktop),
            "{id} desktop"
        );
    }
    for legacy in ["snipaste-legacy", "todo-legacy"] {
        assert!(
            !root.join(legacy).join("aitools.manifest.json").exists(),
            "{legacy} stays v1"
        );
    }
}
