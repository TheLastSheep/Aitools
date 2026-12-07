use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

use aitools_cli::offline_migration::{
    apply_bundle, export_snapshot, init_sandbox, preview_bundle, rollback_sandbox,
};
use base64::{engine::general_purpose::STANDARD, Engine as _};
use serde_json::{json, Value};
use tempfile::TempDir;

fn snapshot(source: &str, id: &str) -> Value {
    json!({"version":1,"source":source,"settings":{},"plugins":[{
        "source_plugin_id":id,"target_plugin_id":id,"data_class":"non_sensitive",
        "documents":[{"id":"item","value":{"text":"payload-sentinel","nested":{"list":[true,null,3,"中文"]}}}],
        "attachments":[]
    }]})
}

fn export(root: &Path, name: &str, snapshot: &Value) -> PathBuf {
    let input = root.join(format!("{name}.json"));
    let output = root.join(format!("{name}.bundle.json"));
    fs::write(&input, serde_json::to_vec(snapshot).unwrap()).unwrap();
    let report = export_snapshot(&input, &output).unwrap();
    assert!(!serde_json::to_string(&report)
        .unwrap()
        .contains("payload-sentinel"));
    output
}

fn assert_rejected(root: &Path, value: &Value) {
    let input = root.join("rejected.json");
    let output = root.join("never-created.json");
    fs::write(&input, serde_json::to_vec(value).unwrap()).unwrap();
    let before = fs::read(&input).unwrap();
    let error = export_snapshot(&input, &output).unwrap_err().to_string();
    assert!(!error.contains("payload-sentinel"));
    assert_eq!(fs::read(input).unwrap(), before);
    assert!(!output.exists());
}

#[test]
fn spec_012_r6_exact_record_budget_roundtrips_and_changed_bundle_invalidates_preview() {
    let dir = TempDir::new().unwrap();
    let mut value = snapshot("aitools", "notes");
    let overhead = serde_json::to_vec(&aitools_core::Document {
        id: "item".into(),
        rev: Some("1-0000000000000000".into()),
        data: json!({"text":""}),
    })
    .unwrap()
    .len();
    value["plugins"][0]["documents"][0]["value"] = json!({"text":"x".repeat(256*1024-overhead)});
    value["plugins"][0]["attachments"] = json!([{"id":"asset","content_type":"application/octet-stream","base64":STANDARD.encode(vec![255_u8;256*1024])}]);
    let b = export(dir.path(), "exact", &value);
    let sandbox = dir.path().join("sandbox");
    init_sandbox(&sandbox).unwrap();
    let preview = preview_bundle(&b, &sandbox).unwrap();
    let mut changed = value.clone();
    changed["settings"] = json!({"theme":"system"});
    let changed_bundle = export(dir.path(), "changed", &changed);
    let pointer = fs::read(sandbox.join("CURRENT")).unwrap();
    assert!(apply_bundle(&changed_bundle, &sandbox, &preview.fingerprint).is_err());
    assert_eq!(pointer, fs::read(sandbox.join("CURRENT")).unwrap());
    let applied = apply_bundle(&b, &sandbox, &preview.fingerprint).unwrap();
    assert_eq!(applied.counts.documents, 1);
    assert_eq!(applied.counts.attachments, 1);
}

#[test]
fn spec_012_r6_rejects_item_counts_input_bytes_attachment_bytes_and_invalid_ids() {
    let dir = TempDir::new().unwrap();
    let mut value = snapshot("aitools", "notes");
    value["plugins"][0]["documents"] = Value::Array(
        (0..1001)
            .map(|i| json!({"id":format!("item-{i}"),"value":{}}))
            .collect(),
    );
    assert_rejected(dir.path(), &value);
    value["plugins"][0]["documents"] = json!([]);
    value["plugins"][0]["attachments"] = Value::Array(
        (0..1001)
            .map(|i| json!({"id":format!("item-{i}"),"content_type":"text/plain","base64":""}))
            .collect(),
    );
    assert_rejected(dir.path(), &value);
    value["plugins"][0]["attachments"] = json!([{"id":"large","content_type":"text/plain","base64":STANDARD.encode(vec![0_u8;256*1024+1])}]);
    assert_rejected(dir.path(), &value);
    for id in [
        "",
        "../escape",
        "x/y",
        "x\\y",
        "x\0y",
        "x..y",
        "_hidden",
        "名字",
        "api-key",
        "account-cache",
        "login-state",
    ] {
        let mut value = snapshot("aitools", "notes");
        value["plugins"][0]["documents"][0]["id"] = json!(id);
        assert_rejected(dir.path(), &value);
    }
    let input = dir.path().join("oversize.json");
    let file = fs::File::create(&input).unwrap();
    file.set_len(16 * 1024 * 1024 + 1).unwrap();
    assert!(export_snapshot(&input, &dir.path().join("oversize.bundle.json")).is_err());
    assert!(!dir.path().join("oversize.bundle.json").exists());
}

#[test]
fn spec_012_r6_rejects_duplicate_attachment_mapping_members_and_unknown_record_fields() {
    let dir = TempDir::new().unwrap();
    let mut value = snapshot("utools", "notes");
    let attachment = json!({"id":"asset","content_type":"text/plain","base64":""});
    value["plugins"][0]["attachments"] = json!([attachment, attachment]);
    assert_rejected(dir.path(), &value);
    let mut value = snapshot("utools", "notes");
    let mut second = value["plugins"][0].clone();
    second["source_plugin_id"] = json!("other");
    value["plugins"].as_array_mut().unwrap().push(second);
    assert_rejected(dir.path(), &value);
    for unknown_location in ["plugin", "document", "attachment"] {
        let mut value = snapshot("ztools", "notes");
        match unknown_location {
            "plugin" => value["plugins"][0]["surprise"] = json!("payload-sentinel"),
            "document" => {
                value["plugins"][0]["documents"][0]["surprise"] = json!("payload-sentinel")
            }
            _ => {
                value["plugins"][0]["attachments"] = json!([{"id":"asset","content_type":"text/plain","base64":"","surprise":"payload-sentinel"}])
            }
        }
        assert_rejected(dir.path(), &value);
    }
    let input = dir.path().join("duplicate-nested.json");
    let raw = serde_json::to_string(&snapshot("ztools", "notes"))
        .unwrap()
        .replace(
            "\"text\":\"payload-sentinel\"",
            "\"text\":\"payload-sentinel\",\"text\":\"second\"",
        );
    fs::write(&input, raw).unwrap();
    assert!(export_snapshot(&input, &dir.path().join("never-created.json")).is_err());
}

#[test]
fn spec_012_r6_merges_independent_sources_retains_values_and_revision_provenance() {
    let dir = TempDir::new().unwrap();
    let sandbox = dir.path().join("sandbox");
    init_sandbox(&sandbox).unwrap();
    let mut previous = None;
    for (source, id) in [
        ("ztools", "notes"),
        ("utools", "tasks"),
        ("aitools", "scratch"),
    ] {
        let b = export(dir.path(), source, &snapshot(source, id));
        let preview = preview_bundle(&b, &sandbox).unwrap();
        let report = apply_bundle(&b, &sandbox, &preview.fingerprint).unwrap();
        if let Some(previous) = previous {
            assert_eq!(report.previous_generation, Some(previous));
        }
        previous = Some(report.current_generation);
    }
    let mut value = snapshot("ztools", "notes");
    value["plugins"][0]["documents"][0]["source_rev"] = json!("999-new-provenance");
    let b = export(dir.path(), "same-value", &value);
    let preview = preview_bundle(&b, &sandbox).unwrap();
    assert_eq!(preview.identical.documents, 1);
    let report = apply_bundle(&b, &sandbox, &preview.fingerprint).unwrap();
    assert!(!report.changed);
    assert_eq!(report.counts.documents, 3);
    assert_eq!(report.counts.plugins, 3);
    let mut value = snapshot("ztools", "notes");
    value["plugins"][0]["documents"][0]["id"] = json!("item-two");
    let b = export(dir.path(), "new-record", &value);
    let preview = preview_bundle(&b, &sandbox).unwrap();
    let report = apply_bundle(&b, &sandbox, &preview.fingerprint).unwrap();
    assert_eq!(report.counts.documents, 4);
    let state: Value = serde_json::from_slice(
        &fs::read(
            sandbox
                .join("generations")
                .join(report.current_generation)
                .join("state.json"),
        )
        .unwrap(),
    )
    .unwrap();
    let notes = state["plugins"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["selection"]["target_plugin_id"] == "notes")
        .unwrap();
    assert_eq!(
        notes["selection"]["documents"][0]["value"],
        value["plugins"][0]["documents"][0]["value"]
    );
    assert!(notes["selection"]["documents"][0]
        .get("source_rev")
        .is_none());
}

#[test]
fn spec_012_r6_no_payload_in_reports_or_errors_and_no_preview_timestamp_changes() {
    let dir = TempDir::new().unwrap();
    let b = export(dir.path(), "safe", &snapshot("ztools", "notes"));
    let sandbox = dir.path().join("sandbox");
    let initialized = init_sandbox(&sandbox).unwrap();
    fn metadata(root: &Path) -> BTreeMap<PathBuf, (u64, std::time::SystemTime)> {
        let mut map = BTreeMap::new();
        for entry in fs::read_dir(root).unwrap() {
            let path = entry.unwrap().path();
            let meta = fs::metadata(&path).unwrap();
            map.insert(path.clone(), (meta.len(), meta.modified().unwrap()));
            if meta.is_dir() {
                map.extend(metadata(&path));
            }
        }
        map
    }
    let before = metadata(dir.path());
    let preview = preview_bundle(&b, &sandbox).unwrap();
    assert_eq!(before, metadata(dir.path()));
    for report in [
        serde_json::to_string(&initialized).unwrap(),
        serde_json::to_string(&preview).unwrap(),
    ] {
        assert!(!report.contains("payload-sentinel"));
        assert!(report.contains("review"));
    }
    assert!(rollback_sandbox(&sandbox, &initialized.current_generation).is_err());
    let pointer = fs::read(sandbox.join("CURRENT")).unwrap();
    fs::write(sandbox.join("LOCK"), b"another writer").unwrap();
    assert!(preview_bundle(&b, &sandbox).is_err());
    assert!(apply_bundle(&b, &sandbox, &preview.fingerprint).is_err());
    assert_eq!(fs::read(sandbox.join("CURRENT")).unwrap(), pointer);
    assert_eq!(fs::read(sandbox.join("LOCK")).unwrap(), b"another writer");
}

#[test]
fn spec_012_r6_mapping_conflicts_and_stale_rollback_preserve_current() {
    let dir = TempDir::new().unwrap();
    let b = export(dir.path(), "one", &snapshot("ztools", "notes"));
    let sandbox = dir.path().join("sandbox");
    let initial = init_sandbox(&sandbox).unwrap();
    let preview = preview_bundle(&b, &sandbox).unwrap();
    apply_bundle(&b, &sandbox, &preview.fingerprint).unwrap();
    let pointer = fs::read(sandbox.join("CURRENT")).unwrap();
    assert!(rollback_sandbox(&sandbox, &initial.current_generation).is_err());
    for (i, source, from, to) in [
        (0, "utools", "notes", "notes"),
        (1, "ztools", "other", "notes"),
        (2, "ztools", "notes", "other"),
    ] {
        let mut value = snapshot(source, from);
        value["plugins"][0]["target_plugin_id"] = json!(to);
        let bundle = export(dir.path(), &format!("conflict-{i}"), &value);
        let p = preview_bundle(&bundle, &sandbox).unwrap();
        assert_eq!(p.conflicts.plugins, 1);
        assert!(apply_bundle(&bundle, &sandbox, &p.fingerprint).is_err());
        assert_eq!(fs::read(sandbox.join("CURRENT")).unwrap(), pointer);
    }
}

#[cfg(unix)]
#[test]
fn spec_012_r6_rejects_special_inputs_and_all_managed_symlinks() {
    use std::os::unix::{fs::symlink, net::UnixListener};
    let dir = TempDir::new().unwrap();
    let socket = dir.path().join("socket");
    let _listener = UnixListener::bind(&socket).unwrap();
    assert!(export_snapshot(&socket, &dir.path().join("out")).is_err());
    let b = export(dir.path(), "one", &snapshot("ztools", "notes"));
    for artifact in [
        "marker",
        "CURRENT",
        "generations",
        "generation",
        "seal.json",
        "db",
        "db/data.mdb",
        "db/lock.mdb",
    ] {
        let sandbox = dir.path().join(artifact.replace('/', "-"));
        let initialized = init_sandbox(&sandbox).unwrap();
        let gen = sandbox
            .join("generations")
            .join(initialized.current_generation);
        let path = match artifact {
            "marker" => sandbox.join(".aitools-migration-sandbox.json"),
            "CURRENT" | "generations" => sandbox.join(artifact),
            "generation" => gen,
            _ => gen.join(artifact),
        };
        let external = dir
            .path()
            .join(format!("saved-{}", artifact.replace('/', "-")));
        fs::rename(&path, &external).unwrap();
        symlink(&external, &path).unwrap();
        assert!(preview_bundle(&b, &sandbox).is_err(), "{artifact}");
    }
}
