//! SPEC-012-R11: manifest compatibility advisories and actionable diagnostics. Synthetic
//! fixtures only; advisories never change acceptance and nothing is executed.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use aitools_cli::legacy_import::{import_legacy, inspect_legacy};
use serde_json::{json, Value};
use zip::write::SimpleFileOptions;
use zip::ZipWriter;

const ADVISORY_MANIFEST: &str = r#"{
  "name":"advisory-fixture",
  "main":"index.html",
  "preload":"preload.js",
  "customRootKey":"ignored",
  "anotherUnknown":{"a":1},
  "features":[{"code":"hello","description":"dropped text","cmds":["hello"]}],
  "tools":{"demo":{"description":"no schema here"}}
}"#;

fn dir_fixture(parent: &Path, name: &str, manifest: &str) -> PathBuf {
    let dir = parent.join(name);
    fs::create_dir(&dir).unwrap();
    fs::write(dir.join("plugin.json"), manifest).unwrap();
    fs::write(
        dir.join("index.html"),
        b"<!doctype html><title>inert</title>\n",
    )
    .unwrap();
    fs::write(dir.join("preload.js"), b"// inert, never executed\n").unwrap();
    dir
}

fn zip_fixture(path: &Path, files: &[(&str, &[u8])]) {
    let mut writer = ZipWriter::new(fs::File::create(path).unwrap());
    for (name, bytes) in files {
        writer
            .start_file(*name, SimpleFileOptions::default())
            .unwrap();
        writer.write_all(bytes).unwrap();
    }
    writer.finish().unwrap();
}

fn risks(source: &Path) -> Vec<String> {
    let report = inspect_legacy(source).unwrap();
    let entry = &report.entries[0];
    // Advisories must never change acceptance.
    assert!(entry.manifest_loadable, "{entry:?}");
    assert!(entry.importable, "{entry:?}");
    assert!(entry.errors.is_empty(), "{entry:?}");
    entry.risks.clone()
}

#[test]
fn spec_012_r11_reports_ignored_keys_dropped_description_and_default_differences() {
    let tmp = tempfile::tempdir().unwrap();
    let source = dir_fixture(tmp.path(), "advisory", ADVISORY_MANIFEST);
    let risks = risks(&source);
    let joined = risks.join("\n");

    assert!(
        joined.contains("2 root manifest key(s) are ignored by this loader"),
        "{joined}"
    );
    assert!(joined.contains("anotherUnknown, customRootKey"), "{joined}");
    assert!(
        joined.contains("1 feature(s) declare `description`, which this loader drops"),
        "{joined}"
    );
    assert!(
        joined.contains("add `explain` to keep the text"),
        "{joined}"
    );
    assert!(
        joined.contains("pluginSetting.single is not declared"),
        "{joined}"
    );
    assert!(joined.contains("1 tool(s) have no inputSchema"), "{joined}");
    assert!(joined.contains("demo"), "{joined}");
    assert!(
        joined.contains("no root `logo` and no `features[].icon`"),
        "{joined}"
    );
}

#[test]
fn spec_012_r11_advisories_apply_to_packages_and_stay_quiet_when_nothing_degrades() {
    let tmp = tempfile::tempdir().unwrap();
    let zip = tmp.path().join("plugin.zip");
    zip_fixture(
        &zip,
        &[
            ("plugin.json", ADVISORY_MANIFEST.as_bytes()),
            ("index.html", b"<!doctype html><title>inert</title>\n"),
            ("preload.js", b"// inert\n"),
        ],
    );
    let joined = risks(&zip).join("\n");
    assert!(
        joined.contains("root manifest key(s) are ignored"),
        "{joined}"
    );
    assert!(joined.contains("no root `logo`"), "{joined}");

    // A manifest that declares everything the loader reads produces no advisory.
    let clean = dir_fixture(
        tmp.path(),
        "clean",
        r#"{"name":"clean-fixture","main":"index.html","logo":"logo.png","pluginSetting":{"single":true,"height":544},"features":[{"code":"hello","explain":"kept","icon":"logo.png","cmds":["hello"]}],"tools":{"demo":{"description":"d","inputSchema":{"type":"object"}}}}"#,
    );
    fs::write(clean.join("logo.png"), b"inert").unwrap();
    let joined = risks(&clean).join("\n");
    assert!(!joined.contains("ignored by this loader"), "{joined}");
    assert!(!joined.contains("declare `description`"), "{joined}");
    assert!(
        !joined.contains("pluginSetting.single is not declared"),
        "{joined}"
    );
    assert!(!joined.contains("no inputSchema"), "{joined}");
    assert!(!joined.contains("no root `logo`"), "{joined}");
}

#[test]
fn spec_012_r11_fixable_refusals_and_errors_state_the_required_action() {
    let tmp = tempfile::tempdir().unwrap();

    // A v2-only root cannot be imported as a v1 plugin.
    let bare = tmp.path().join("v2-only");
    fs::create_dir(&bare).unwrap();
    fs::write(
        bare.join("aitools.manifest.json"),
        br#"{"id":"v2","name":"v2","version":"1.0.0"}"#,
    )
    .unwrap();
    fs::write(bare.join("index.html"), b"inert").unwrap();
    let report = inspect_legacy(&bare).unwrap();
    let errors = report.entries[0].errors.join("\n");
    assert!(errors.contains("unsupported directory"), "{errors}");
    assert!(errors.contains("To proceed:"), "{errors}");

    // Missing entrypoint.
    let no_entry = dir_fixture(tmp.path(), "no-entry", r#"{"name":"no-entry"}"#);
    let report = inspect_legacy(&no_entry).unwrap();
    let errors = report.entries[0].errors.join("\n");
    assert!(errors.contains("missing entrypoint"), "{errors}");
    assert!(
        errors.contains("To proceed: declare `main` (or `development.main`) or `preload`"),
        "{errors}"
    );

    // Non-string, escaping and missing entrypoints.
    let bad = dir_fixture(
        tmp.path(),
        "bad",
        r#"{"name":"bad","main":"index.html","preload":"../escape.js","logo":"absent.png","wasm_entry":7}"#,
    );
    let report = inspect_legacy(&bad).unwrap();
    let errors = report.entries[0].errors.join("\n");
    assert!(errors.contains("must be a string. To proceed:"), "{errors}");
    assert!(
        errors.contains("escaping or non-local entrypoint manifest.preload"),
        "{errors}"
    );
    assert!(
        errors.contains("use a relative path inside the plugin without"),
        "{errors}"
    );
    assert!(
        errors.contains("missing/non-file entrypoint manifest.logo: absent.png"),
        "{errors}"
    );
    assert!(
        errors.contains("add that file to the plugin or correct the path"),
        "{errors}"
    );

    // A wrongly typed entrypoint that fails deserialization still states the action.
    let mistyped = dir_fixture(
        tmp.path(),
        "mistyped",
        r#"{"name":"mistyped","main":7,"features":[{"code":"hello","cmds":["hello"]}]}"#,
    );
    let report = inspect_legacy(&mistyped).unwrap();
    let errors = report.entries[0].errors.join("\n");
    assert!(errors.contains("field of the wrong type"), "{errors}");
    assert!(
        errors.contains("must be a relative path string"),
        "{errors}"
    );

    // Unsupported input kind.
    let text = tmp.path().join("plugin.txt");
    fs::write(&text, b"inert").unwrap();
    let report = inspect_legacy(&text).unwrap();
    let errors = report.entries[0].errors.join("\n");
    assert!(errors.contains("unsupported input"), "{errors}");
    assert!(
        errors.contains("To proceed: supply one of those supported inputs"),
        "{errors}"
    );

    // Existing destination is never overwritten.
    let source = dir_fixture(
        tmp.path(),
        "importable",
        r#"{"name":"importable","main":"index.html","features":[{"code":"hello","cmds":["hello"]}]}"#,
    );
    let destination = tmp.path().join("out");
    fs::create_dir(&destination).unwrap();
    let error = import_legacy(&source, &destination)
        .unwrap_err()
        .to_string();
    assert!(error.contains("destination already exists"), "{error}");
    assert!(
        error.contains("To proceed: choose a new destination directory name"),
        "{error}"
    );
}

#[test]
fn spec_012_r11_advisories_are_bounded_and_sorted() {
    let tmp = tempfile::tempdir().unwrap();
    let mut manifest = json!({
        "name": "bounded",
        "main": "index.html",
        "logo": "logo.png",
        "pluginSetting": {"single": true},
        "features": [{"code": "hello", "explain": "kept", "cmds": ["hello"]}],
    });
    let object = manifest.as_object_mut().unwrap();
    for index in 0..40 {
        object.insert(format!("unknown{index:02}"), Value::from(index));
    }
    let source = dir_fixture(tmp.path(), "bounded", &manifest.to_string());
    fs::write(source.join("logo.png"), b"inert").unwrap();
    let joined = risks(&source).join("\n");
    assert!(
        joined.contains("40 root manifest key(s) are ignored"),
        "{joined}"
    );
    assert!(joined.contains("unknown00, unknown01"), "{joined}");
    assert!(joined.contains("unknown15"), "{joined}");
    assert!(!joined.contains("unknown16"), "{joined}");
    assert!(joined.contains(", …"), "{joined}");
}
