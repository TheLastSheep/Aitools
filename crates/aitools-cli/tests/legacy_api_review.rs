//! SPEC-012-R9: static frozen-global API usage review. Synthetic fixtures only; no plugin
//! code is ever executed, and every source stays byte-identical after inspection.

use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use aitools_cli::legacy_import::inspect_legacy;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use zip::write::SimpleFileOptions;
use zip::ZipWriter;

const MANIFEST: &str = r#"{"name":"api-review","version":"1.0.0","main":"index.html","preload":"preload.js","features":[{"code":"original.command","cmds":["hello"]}]}"#;

fn dir_fixture(parent: &Path, name: &str, index: &[u8], preload: &[u8]) -> PathBuf {
    let dir = parent.join(name);
    fs::create_dir(&dir).unwrap();
    fs::write(dir.join("plugin.json"), MANIFEST).unwrap();
    fs::write(dir.join("index.html"), index).unwrap();
    fs::write(dir.join("preload.js"), preload).unwrap();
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

fn asar_fixture(path: &Path, files: &[(&str, &[u8])]) {
    let mut payload = Vec::new();
    let mut entries = serde_json::Map::new();
    for (name, bytes) in files {
        entries.insert(
            (*name).to_string(),
            json!({"offset": payload.len().to_string(), "size": bytes.len()}),
        );
        payload.extend_from_slice(bytes);
    }
    let header = serde_json::to_vec(&json!({"files": entries})).unwrap();
    let aligned = (header.len() + 3) & !3;
    let mut bytes = Vec::new();
    bytes.extend(4u32.to_le_bytes());
    bytes.extend(((aligned + 8) as u32).to_le_bytes());
    bytes.extend(((aligned + 4) as u32).to_le_bytes());
    bytes.extend((header.len() as u32).to_le_bytes());
    bytes.extend(&header);
    bytes.resize(16 + aligned, 0);
    bytes.extend(&payload);
    fs::write(path, bytes).unwrap();
}

fn hashes(root: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    fn visit(root: &Path, dir: &Path, out: &mut BTreeMap<PathBuf, Vec<u8>>) {
        for item in fs::read_dir(dir).unwrap() {
            let path = item.unwrap().path();
            if path.is_dir() {
                visit(root, &path, out);
            } else {
                out.insert(
                    path.strip_prefix(root).unwrap().to_path_buf(),
                    Sha256::digest(fs::read(path).unwrap()).to_vec(),
                );
            }
        }
    }
    let mut out = BTreeMap::new();
    visit(root, root, &mut out);
    out
}

fn entry(source: &Path) -> Value {
    let report = inspect_legacy(source).unwrap();
    assert!(!report.runtime_compatibility_verified);
    serde_json::to_value(&report.entries[0]).unwrap()
}

fn file_hash(path: &Path) -> Vec<u8> {
    Sha256::digest(fs::read(path).unwrap()).to_vec()
}

fn members(value: &Value) -> Vec<String> {
    value["api_members"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m.as_str().unwrap().to_owned())
        .collect()
}

fn globals(value: &Value) -> Vec<String> {
    value["api_globals"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m.as_str().unwrap().to_owned())
        .collect()
}

#[test]
fn spec_012_r9_reports_static_frozen_global_usage_without_executing() {
    let tmp = tempfile::tempdir().unwrap();
    let marker = tmp.path().join("executed.marker");
    let index = br#"<script>
window.utools.db.get('k');
utools.showNotification('hi');
globalThis.utools.copyText('x');
self.rubick.outPlugin();
myutools.db.get('decoy');
other.utools.db.get('decoy');
utoolsX.db.get('decoy');
</script>
"#;
    let preload = format!(
        "// never execute\nrequire('fs').writeFileSync({:?}, 'x');\nwindow.ztools.shell.openPath('/tmp');\n",
        marker.display().to_string()
    );
    let source = dir_fixture(tmp.path(), "source", index, preload.as_bytes());
    let before = hashes(&source);

    let report = entry(&source);
    assert_eq!(report["manifest_loadable"], true, "{report}");
    assert_eq!(report["importable"], true, "{report}");
    assert_eq!(globals(&report), ["rubick", "utools", "ztools"]);
    assert_eq!(
        members(&report),
        [
            "rubick.outPlugin",
            "utools.copyText",
            "utools.db",
            "utools.showNotification",
            "ztools.shell"
        ]
    );
    assert!(report["risks"].to_string().contains("static API scan only"));
    assert!(report["risks"].to_string().contains("no runtime parity"));
    // Inspection is read-only and never evaluates the preload.
    assert_eq!(before, hashes(&source));
    assert!(!marker.exists());
}

#[test]
fn spec_012_r9_does_not_detect_destructuring_aliasing_or_dynamic_access() {
    let tmp = tempfile::tempdir().unwrap();
    let index = br#"<script>
const { db, shell } = window.utools;
const bridge = window.ztools;
bridge.db.get('x');
window['utools'].db.get('y');
</script>
"#;
    let source = dir_fixture(tmp.path(), "source", index, b"// inert\n");
    let report = entry(&source);
    assert_eq!(report["importable"], true, "{report}");
    assert!(globals(&report).is_empty(), "{report}");
    assert!(members(&report).is_empty(), "{report}");
    assert!(!report["risks"].to_string().contains("static API scan only"));
}

#[test]
fn spec_012_r9_unscanned_entrypoints_are_risks_not_refusals() {
    let tmp = tempfile::tempdir().unwrap();
    let oversized = dir_fixture(
        tmp.path(),
        "oversized",
        &vec![b'a'; 1024 * 1024 + 1],
        b"window.utools.db.get('k');\n",
    );
    let report = entry(&oversized);
    assert_eq!(report["importable"], true, "{report}");
    assert!(report["risks"].to_string().contains("scan limit"));
    // The still-scanned preload is reported even though main was skipped.
    assert_eq!(members(&report), ["utools.db"]);

    let binary = dir_fixture(tmp.path(), "binary", b"inert", &[0xff, 0xfe, 0x00, 0x41]);
    let report = entry(&binary);
    assert_eq!(report["importable"], true, "{report}");
    assert!(report["risks"].to_string().contains("not UTF-8 text"));
    assert!(globals(&report).is_empty(), "{report}");
}

#[test]
fn spec_012_r9_reviews_zip_and_asar_entrypoints() {
    let tmp = tempfile::tempdir().unwrap();
    let index = b"<script>window.utools.db.get('k');</script>\n";
    let preload = b"// never execute\nztools.shell.openPath('/tmp');\n";

    let zip = tmp.path().join("plugin.zip");
    zip_fixture(
        &zip,
        &[
            ("plugin.json", MANIFEST.as_bytes()),
            ("index.html", index),
            ("preload.js", preload),
        ],
    );
    let before = file_hash(&zip);
    let report = entry(&zip);
    assert_eq!(report["kind"], "zip", "{report}");
    assert_eq!(report["importable"], true, "{report}");
    assert_eq!(globals(&report), ["utools", "ztools"]);
    assert_eq!(members(&report), ["utools.db", "ztools.shell"]);
    assert_eq!(before, file_hash(&zip));

    let asar = tmp.path().join("plugin.asar");
    asar_fixture(
        &asar,
        &[
            ("plugin.json", MANIFEST.as_bytes()),
            ("index.html", index),
            ("preload.js", preload),
        ],
    );
    let before = file_hash(&asar);
    let report = entry(&asar);
    assert_eq!(report["kind"], "asar", "{report}");
    assert_eq!(report["importable"], true, "{report}");
    assert_eq!(members(&report), ["utools.db", "ztools.shell"]);
    assert_eq!(before, file_hash(&asar));
}
