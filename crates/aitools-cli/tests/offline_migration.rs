use std::{collections::BTreeMap, fs, path::Path};

use aitools_cli::offline_migration::{
    apply_bundle, export_snapshot, init_sandbox, preview_bundle, rollback_sandbox,
};
use aitools_core::StorageEngine;
use serde_json::{json, Value};
use tempfile::TempDir;

fn snapshot() -> Value {
    json!({
        "version": 1, "source": "ztools", "settings": {"theme": "dark"},
        "plugins": [{"source_plugin_id": "notes__dev", "target_plugin_id": "notes__dev",
            "data_class": "non_sensitive",
            "documents": [{"id": "note-1", "value": {"text": "reviewed fixture"}, "source_rev": "9-upstream"}],
            "attachments": [{"id": "picture-1", "content_type": "application/octet-stream", "base64": "AAEC/w=="}]
        }]
    })
}

fn bundle(dir: &Path, name: &str, value: &Value) -> std::path::PathBuf {
    let source = dir.join(format!("{name}-source.json"));
    let output = dir.join(format!("{name}-bundle.json"));
    fs::write(&source, serde_json::to_vec(value).unwrap()).unwrap();
    export_snapshot(&source, &output).unwrap();
    output
}

fn files(root: &Path) -> BTreeMap<String, Vec<u8>> {
    fn walk(root: &Path, path: &Path, map: &mut BTreeMap<String, Vec<u8>>) {
        for entry in fs::read_dir(path).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                walk(root, &path, map);
            } else {
                map.insert(
                    path.strip_prefix(root).unwrap().to_string_lossy().into(),
                    fs::read(&path).unwrap(),
                );
            }
        }
    }
    let mut result = BTreeMap::new();
    walk(root, root, &mut result);
    result
}

#[test]
fn spec_012_r6_roundtrip_preview_backup_rollback_and_local_revisions() {
    let dir = TempDir::new().unwrap();
    let b = bundle(dir.path(), "one", &snapshot());
    let sandbox = dir.path().join("sandbox");
    let initial = init_sandbox(&sandbox).unwrap();
    let baseline = files(
        &sandbox
            .join("generations")
            .join(&initial.current_generation),
    );
    let before = files(dir.path());
    let preview = preview_bundle(&b, &sandbox).unwrap();
    assert_eq!(before, files(dir.path()), "preview must not even open LMDB");
    assert_eq!(preview.counts.documents, 1);
    assert_eq!(preview.conflicts.documents, 0);
    let applied = apply_bundle(&b, &sandbox, &preview.fingerprint).unwrap();
    assert_eq!(
        applied.previous_generation.as_deref(),
        Some(initial.current_generation.as_str())
    );
    assert_eq!(
        baseline,
        files(
            &sandbox
                .join("generations")
                .join(&initial.current_generation)
        )
    );
    let gen = sandbox
        .join("generations")
        .join(&applied.current_generation);
    let settings: Value =
        serde_json::from_slice(&fs::read(gen.join("settings.json")).unwrap()).unwrap();
    assert_eq!(settings["local_storage"]["aitools:theme"], "dark");
    // Open a COPY: StorageEngine::open mutates a database, so never open the sealed original.
    let readback = dir.path().join("readback");
    fs::create_dir(&readback).unwrap();
    for entry in fs::read_dir(gen.join("db")).unwrap() {
        let entry = entry.unwrap();
        fs::copy(entry.path(), readback.join(entry.file_name())).unwrap();
    }
    let db = StorageEngine::open(&readback).unwrap();
    let doc = db.get_doc("notes__dev", "note-1").unwrap().unwrap();
    assert_eq!(doc.data, json!({"text": "reviewed fixture"}));
    assert!(doc.rev.as_deref().unwrap().starts_with("1-"));
    assert_ne!(doc.rev.as_deref(), Some("9-upstream"));
    assert!(db.get_doc("notes", "note-1").unwrap().is_none());
    assert_eq!(
        db.get_attachment("notes__dev", "picture-1")
            .unwrap()
            .unwrap()
            .data,
        [0, 1, 2, 255]
    );
    drop(db);
    let rolled = rollback_sandbox(&sandbox, &applied.current_generation).unwrap();
    assert_eq!(rolled.current_generation, initial.current_generation);
    assert_eq!(
        baseline,
        files(&sandbox.join("generations").join(&rolled.current_generation))
    );
    assert!(gen.is_dir());
}

#[test]
fn spec_012_r6_conflicts_stale_target_binding_and_idempotency() {
    let dir = TempDir::new().unwrap();
    let b = bundle(dir.path(), "one", &snapshot());
    let a = dir.path().join("a");
    let other = dir.path().join("other");
    init_sandbox(&a).unwrap();
    init_sandbox(&other).unwrap();
    let p = preview_bundle(&b, &a).unwrap();
    assert!(apply_bundle(&b, &other, &p.fingerprint).is_err());
    let applied = apply_bundle(&b, &a, &p.fingerprint).unwrap();
    assert!(apply_bundle(&b, &a, &p.fingerprint).is_err());
    let p2 = preview_bundle(&b, &a).unwrap();
    let before = files(&a);
    assert_eq!(
        apply_bundle(&b, &a, &p2.fingerprint)
            .unwrap()
            .current_generation,
        applied.current_generation
    );
    assert_eq!(before, files(&a));
    let mut changed = snapshot();
    changed["settings"]["theme"] = json!("light");
    changed["plugins"][0]["documents"][0]["value"] = json!({"text": "different"});
    changed["plugins"][0]["attachments"][0]["base64"] = json!("Aw==");
    let b2 = bundle(dir.path(), "two", &changed);
    let conflict = preview_bundle(&b2, &a).unwrap();
    assert_eq!(conflict.conflicts.documents, 1);
    assert_eq!(conflict.conflicts.attachments, 1);
    assert_eq!(conflict.conflicts.settings, 1);
    assert!(apply_bundle(&b2, &a, &conflict.fingerprint).is_err());
    assert_eq!(before, files(&a));
}

#[test]
fn spec_012_r6_rejects_unknown_duplicates_credentials_and_bounds_without_leaks() {
    let dir = TempDir::new().unwrap();
    let mut cases = Vec::new();
    let mut v = snapshot();
    v["settings"]["theme"] = Value::Null;
    cases.push(v);
    let mut v = snapshot();
    v["plugins"][0]["documents"][0]["source_rev"] = Value::Null;
    cases.push(v);
    let mut v = snapshot();
    v["version"] = json!(2);
    cases.push(v);
    let mut v = snapshot();
    v["unknown-secret"] = json!("SENTINEL");
    cases.push(v);
    let mut v = snapshot();
    v["settings"]["hotkey"] = json!("SENTINEL");
    cases.push(v);
    let mut v = snapshot();
    v["plugins"][0]["data_class"] = json!("sensitive");
    cases.push(v);
    let mut v = snapshot();
    v["plugins"][0]["target_plugin_id"] = json!("notes");
    cases.push(v);
    let mut v = snapshot();
    v["plugins"][0]["documents"][0]["id"] = json!("session-SENTINEL");
    cases.push(v);
    let mut v = snapshot();
    v["plugins"][0]["documents"][0]["value"] = json!({"nested": [{"accessToken": "SENTINEL"}]});
    cases.push(v);
    let mut v = snapshot();
    let duplicate = v["plugins"][0].clone();
    v["plugins"].as_array_mut().unwrap().push(duplicate);
    cases.push(v);
    let mut v = snapshot();
    let duplicate = v["plugins"][0]["documents"][0].clone();
    v["plugins"][0]["documents"]
        .as_array_mut()
        .unwrap()
        .push(duplicate);
    cases.push(v);
    let mut v = snapshot();
    v["plugins"][0]["attachments"][0]["base64"] = json!("%%%SENTINEL");
    cases.push(v);
    let mut v = snapshot();
    v["plugins"][0]["documents"][0]["value"] = json!({"text": "x".repeat(256 * 1024)});
    cases.push(v);
    let mut v = snapshot();
    v["plugins"][0]["documents"][0]["value"] = json!({"_id": "shadow"});
    cases.push(v);
    for (i, v) in cases.iter().enumerate() {
        let source = dir.path().join(format!("bad-{i}.json"));
        let output = dir.path().join(format!("bad-{i}-bundle.json"));
        fs::write(&source, serde_json::to_vec(v).unwrap()).unwrap();
        let error = export_snapshot(&source, &output).unwrap_err().to_string();
        assert!(!error.contains("SENTINEL"));
        assert!(!output.exists());
    }
    let duplicate_json = dir.path().join("duplicate.json");
    fs::write(
        &duplicate_json,
        r#"{"version":1,"version":1,"source":"ztools","settings":{},"plugins":[]}"#,
    )
    .unwrap();
    assert!(export_snapshot(&duplicate_json, &dir.path().join("dup-out")).is_err());
}

#[test]
fn spec_012_r6_bundle_checksums_counts_and_exclusive_output() {
    let dir = TempDir::new().unwrap();
    let source = dir.path().join("source.json");
    fs::write(&source, serde_json::to_vec(&snapshot()).unwrap()).unwrap();
    let b = dir.path().join("bundle.json");
    export_snapshot(&source, &b).unwrap();
    let original = fs::read(&b).unwrap();
    assert!(export_snapshot(&source, &b).is_err());
    assert_eq!(fs::read(&b).unwrap(), original);
    assert!(export_snapshot(&source, &source).is_err());
    let sandbox = dir.path().join("sandbox");
    init_sandbox(&sandbox).unwrap();
    assert!(init_sandbox(&sandbox).is_err());
    for field in ["version", "payload_sha256", "counts", "payload_bytes"] {
        let mut value: Value = serde_json::from_slice(&original).unwrap();
        value[field] = match field {
            "payload_sha256" => json!("0".repeat(64)),
            "counts" => json!({"plugins":0,"settings":0,"documents":0,"attachments":0}),
            _ => json!(999),
        };
        fs::write(&b, serde_json::to_vec(&value).unwrap()).unwrap();
        let before = files(&sandbox);
        assert!(preview_bundle(&b, &sandbox).is_err());
        assert!(apply_bundle(&b, &sandbox, "invalid").is_err());
        assert_eq!(before, files(&sandbox));
    }
}

#[test]
fn spec_012_r6_locks_tampered_current_backup_db_and_foreign_files() {
    for target in [
        "CURRENT",
        "current-state",
        "current-db",
        "backup-db",
        "settings",
        "foreign",
        "lock",
    ] {
        let dir = TempDir::new().unwrap();
        let b = bundle(dir.path(), "one", &snapshot());
        let sandbox = dir.path().join("sandbox");
        let initial = init_sandbox(&sandbox).unwrap();
        let p = preview_bundle(&b, &sandbox).unwrap();
        let applied = apply_bundle(&b, &sandbox, &p.fingerprint).unwrap();
        let current = sandbox
            .join("generations")
            .join(&applied.current_generation);
        let previous = sandbox
            .join("generations")
            .join(&initial.current_generation);
        let path = match target {
            "CURRENT" => sandbox.join("CURRENT"),
            "current-state" => current.join("state.json"),
            "current-db" => current.join("db/data.mdb"),
            "backup-db" => previous.join("db/data.mdb"),
            "settings" => current.join("settings.json"),
            "foreign" => sandbox.join("foreign"),
            _ => sandbox.join("LOCK"),
        };
        fs::write(path, b"tampered").unwrap();
        let before = files(&sandbox);
        assert!(
            rollback_sandbox(&sandbox, &applied.current_generation).is_err(),
            "{target}"
        );
        assert_eq!(before, files(&sandbox), "{target}");
    }
}

#[cfg(unix)]
#[test]
fn spec_012_r6_rejects_symlinks_and_overlapping_bundle() {
    use std::os::unix::fs::symlink;
    let dir = TempDir::new().unwrap();
    let b = bundle(dir.path(), "one", &snapshot());
    let sandbox = dir.path().join("sandbox");
    let initialized = init_sandbox(&sandbox).unwrap();
    let alias = dir.path().join("alias");
    symlink(&sandbox, &alias).unwrap();
    assert!(preview_bundle(&b, &alias).is_err());
    let internal = sandbox.join("input.json");
    fs::copy(&b, &internal).unwrap();
    assert!(preview_bundle(&internal, &sandbox).is_err());
    fs::remove_file(&internal).unwrap();
    let state = sandbox
        .join("generations")
        .join(initialized.current_generation)
        .join("state.json");
    fs::remove_file(&state).unwrap();
    symlink(&b, &state).unwrap();
    assert!(preview_bundle(&b, &sandbox).is_err());
}
