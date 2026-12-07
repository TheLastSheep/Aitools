//! SPEC-012-R10: an official-shape uTools 8.0 manifest without `name` stays refused, with an
//! actionable diagnostic. Synthetic fixtures only; nothing is executed or written.

use std::fs;
use std::path::Path;

use aitools_cli::legacy_import::inspect_legacy;

fn fixture(parent: &Path, name: &str, manifest: &str) -> std::path::PathBuf {
    let dir = parent.join(name);
    fs::create_dir(&dir).unwrap();
    fs::write(dir.join("plugin.json"), manifest).unwrap();
    fs::write(
        dir.join("index.html"),
        b"<!doctype html><title>inert</title>\n",
    )
    .unwrap();
    fs::write(dir.join("logo.png"), b"inert").unwrap();
    dir
}

#[test]
fn spec_012_r10_missing_name_is_refused_with_an_actionable_diagnostic() {
    let tmp = tempfile::tempdir().unwrap();
    // Official uTools 8.0 minimal shape: no `name`, `version`, `description` or `author`.
    let source = fixture(
        tmp.path(),
        "utools-shape",
        r#"{"main":"index.html","logo":"logo.png","features":[{"code":"hello","cmds":["hello"]}]}"#,
    );

    let report = inspect_legacy(&source).unwrap();
    let entry = &report.entries[0];
    assert_eq!(entry.kind, "unpacked_directory");
    assert!(!entry.manifest_loadable, "{entry:?}");
    assert!(!entry.importable, "{entry:?}");
    // No name is derived from pluginName, the directory, the package or `main`.
    assert!(entry.plugin_id.is_none(), "{entry:?}");
    let errors = entry.errors.join("\n");
    assert!(errors.contains("plugin.json has no `name`"), "{errors}");
    assert!(
        errors.contains("derives the plugin id from `name`"),
        "{errors}"
    );
    assert!(
        errors.contains("uTools 8.0 official plugin.json documents no `name`"),
        "{errors}"
    );
    assert!(
        errors.contains("no name is derived automatically"),
        "{errors}"
    );
}

#[test]
fn spec_012_r10_null_name_and_named_manifests_keep_their_existing_outcomes() {
    let tmp = tempfile::tempdir().unwrap();
    let null_name = fixture(
        tmp.path(),
        "null-name",
        r#"{"name":null,"main":"index.html","logo":"logo.png","features":[{"code":"hello","cmds":["hello"]}]}"#,
    );
    let report = inspect_legacy(&null_name).unwrap();
    let entry = &report.entries[0];
    assert!(!entry.importable, "{entry:?}");
    assert!(
        entry
            .errors
            .join("\n")
            .contains("plugin.json has no `name`"),
        "{entry:?}"
    );

    // A manifest that does declare `name` is unaffected by the diagnostic.
    let named = fixture(
        tmp.path(),
        "named",
        r#"{"name":"r10-control","main":"index.html","logo":"logo.png","features":[{"code":"hello","cmds":["hello"]}]}"#,
    );
    let report = inspect_legacy(&named).unwrap();
    let entry = &report.entries[0];
    assert!(entry.importable, "{entry:?}");
    assert_eq!(entry.plugin_id.as_deref(), Some("r10-control"));
    assert!(
        !entry
            .errors
            .join("\n")
            .contains("plugin.json has no `name`"),
        "{entry:?}"
    );
}
