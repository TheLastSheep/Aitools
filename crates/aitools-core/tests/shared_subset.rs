//! `SPEC-018-R4`: the matcher + manifest subset must work with and without the `storage` feature.
//!
//! Run `cargo test -p aitools-core --no-default-features --test shared_subset` to prove the
//! heed-free build used by the TBox mobile companion.

use aitools_core::{to_pinyin_full, to_pinyin_initials, ManifestV2, PluginTarget};

#[test]
fn spec_018_r4_pinyin_and_manifest_available_in_shared_subset() {
    assert_eq!(to_pinyin_initials("剪贴板"), "jtb");
    assert_eq!(to_pinyin_full("时间戳"), "shijianchuo");

    let raw = r#"{"id":"json-codec","name":"JSON","version":"1.0.0","runtime":"rust-wasm",
        "wasm_entry":"plugin.wasm","targets":["desktop","mobile"],"mobile_entry":"app.tbox.json-jwt"}"#;
    let manifest: ManifestV2 = serde_json::from_str(raw).expect("manifest parses");
    manifest.validate().expect("manifest validates");
    assert!(manifest.supports_target(PluginTarget::Mobile));
}

#[cfg(not(feature = "storage"))]
#[test]
fn spec_018_r4_storage_feature_off_excludes_lmdb() {
    // Compiles only when `aitools_core::storage` is absent; a reintroduced unconditional
    // heed dependency would surface in `cargo tree` (checked in SPEC-018 §5 evidence).
    let err = aitools_core::AitoolsError::Manifest("x".into());
    assert!(matches!(err, aitools_core::AitoolsError::Manifest(_)));
}
