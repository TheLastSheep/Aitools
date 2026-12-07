use std::{collections::BTreeMap, fs, path::Path};

use aitools_cli::offline_migration::{
    apply_bundle, export_snapshot, export_ztools, init_sandbox, preview_bundle, rollback_sandbox,
};
use serde_json::{json, Value};
use tempfile::TempDir;

const MAX_RAW: usize = 256 * 1024;
const MAX_INPUT: usize = 16 * 1024 * 1024;

fn selection() -> Value {
    json!({"version":1,"format":"ztools-single-record-exports","settings":[],"plugins":[{
        "source_plugin_id":"notes","target_plugin_id":"mapped-notes","data_class":"non_sensitive",
        "documents":[{"file":"record.json","id":"prefs"}]
    }]})
}

fn raw() -> Value {
    json!({"_id":"PLUGIN/notes/prefs","_rev":"9-upstream","text":"payload-sentinel",
        "nested":{"list":[null,true,3,"中文"]}})
}

fn host() -> Value {
    json!({"_id":"ZTOOLS/settings-general","_rev":"4-host","data":{"theme":"dark",
        "hotkey":"omitted-value-sentinel","account-sentinel":{"token":"omitted-secret-sentinel"}}})
}

fn write_json(path: &Path, value: &Value) {
    fs::write(path, serde_json::to_vec(value).unwrap()).unwrap();
}

fn fixture(manifest: &Value, record: &Value) -> TempDir {
    let dir = TempDir::new().unwrap();
    write_json(&dir.path().join("selection.json"), manifest);
    write_json(&dir.path().join("record.json"), record);
    write_json(&dir.path().join("settings.json"), &host());
    dir
}

fn input_bytes(root: &Path) -> BTreeMap<String, Vec<u8>> {
    fs::read_dir(root)
        .unwrap()
        .map(|entry| {
            let entry = entry.unwrap();
            (
                entry.file_name().to_str().unwrap().into(),
                fs::read(entry.path()).unwrap(),
            )
        })
        .collect()
}

fn reject(root: &Path) -> String {
    let before = input_bytes(root);
    let out = root.join("never-created.json");
    let error = export_ztools(&root.join("selection.json"), &out)
        .unwrap_err()
        .to_string();
    for private in [
        "payload-sentinel",
        "omitted-value-sentinel",
        "account-sentinel",
        "omitted-secret-sentinel",
    ] {
        assert!(!error.contains(private), "{error}");
    }
    assert!(!out.exists());
    assert_eq!(before, input_bytes(root));
    error
}

#[test]
fn spec_012_r8_preserves_documents_dbstorage_theme_namespaces_and_r6_flow() {
    let mut manifest = selection();
    manifest["settings"] = json!([{"file":"settings.json","fields":["theme"]}]);
    manifest["plugins"][0]["documents"] = json!([
        {"file":"record.json","id":"prefs"}, {"file":"storage.json","id":"counter"}
    ]);
    manifest["plugins"].as_array_mut().unwrap().push(json!({
        "source_plugin_id":"notes__dev","target_plugin_id":"mapped-notes__dev","data_class":"non_sensitive",
        "documents":[{"file":"dev.json","id":"prefs"}]
    }));
    let dir = fixture(&manifest, &raw());
    write_json(
        &dir.path().join("storage.json"),
        &json!({
            "_id":"PLUGIN/notes/counter","_rev":"2-counter","value":{"n":1},"data":{"keep":true},"id":"business-id"
        }),
    );
    write_json(
        &dir.path().join("dev.json"),
        &json!({"_id":"PLUGIN/notes__dev/prefs","_rev":"3-dev","value":"dev-sentinel"}),
    );
    // Unselected files are not inspected or discovered, including invalid JSON.
    fs::write(dir.path().join("unselected.json"), b"not JSON").unwrap();
    let before = input_bytes(dir.path());
    let output = dir.path().join("bundle.json");
    let report = export_ztools(&dir.path().join("selection.json"), &output).unwrap();
    let summary = serde_json::to_value(report).unwrap();
    assert_eq!(summary["adapter"], "ztools-single-record-exports");
    assert_eq!(summary["input_files"], 4);
    assert_eq!(summary["omitted_settings_fields"], 2);
    assert_eq!(summary["attachments_supported"], false);
    assert_eq!(
        summary["counts"],
        json!({"settings":1,"plugins":2,"documents":3,"attachments":0})
    );
    assert!(summary.get("payload_sha256").is_some());
    assert!(summary.get("review_required").is_some());
    assert!(
        summary.get("export").is_none(),
        "R6 report fields must be flattened"
    );
    for sentinel in [
        "payload-sentinel",
        "omitted-value-sentinel",
        "account-sentinel",
        "omitted-secret-sentinel",
        "dev-sentinel",
    ] {
        assert!(!summary.to_string().contains(sentinel));
    }
    let encoded = fs::read(&output).unwrap();
    let bundle: Value = serde_json::from_slice(&encoded).unwrap();
    let payload = &bundle["payload"];
    let curated = dir.path().join("curated.json");
    let curated_output = dir.path().join("curated-bundle.json");
    write_json(&curated, payload);
    export_snapshot(&curated, &curated_output).unwrap();
    assert_eq!(
        encoded,
        fs::read(curated_output).unwrap(),
        "R6 and R8 must share the canonical bundle contract"
    );
    assert_eq!(payload["source"], "ztools");
    assert_eq!(payload["settings"], json!({"theme":"dark"}));
    assert_eq!(
        payload["plugins"][0]["documents"][0],
        json!({
            "id":"prefs","source_rev":"9-upstream","value":{"text":"payload-sentinel","nested":{"list":[null,true,3,"中文"]}}
        })
    );
    assert_eq!(
        payload["plugins"][0]["documents"][1],
        json!({
            "id":"counter","source_rev":"2-counter","value":{"value":{"n":1},"data":{"keep":true},"id":"business-id"}
        })
    );
    assert_eq!(payload["plugins"][1]["source_plugin_id"], "notes__dev");
    assert_eq!(
        payload["plugins"][1]["target_plugin_id"],
        "mapped-notes__dev"
    );
    assert_eq!(payload["plugins"][1]["documents"][0]["source_rev"], "3-dev");
    for omitted in [
        "4-host",
        "omitted-value-sentinel",
        "account-sentinel",
        "omitted-secret-sentinel",
    ] {
        assert!(!String::from_utf8_lossy(&encoded).contains(omitted));
    }
    let second = dir.path().join("bundle-again.json");
    export_ztools(&dir.path().join("selection.json"), &second).unwrap();
    assert_eq!(encoded, fs::read(second).unwrap());
    let sandbox = dir.path().join("sandbox");
    let initial = init_sandbox(&sandbox).unwrap();
    let preview = preview_bundle(&output, &sandbox).unwrap();
    let applied = apply_bundle(&output, &sandbox, &preview.fingerprint).unwrap();
    assert_eq!(applied.counts.documents, 3);
    assert_eq!(
        applied.previous_generation,
        Some(initial.current_generation.clone())
    );
    let rolled = rollback_sandbox(&sandbox, &applied.current_generation).unwrap();
    assert_eq!(rolled.current_generation, initial.current_generation);
    assert!(sandbox
        .join("generations")
        .join(applied.current_generation)
        .is_dir());
    for (name, bytes) in before {
        assert_eq!(bytes, fs::read(dir.path().join(name)).unwrap());
    }
}

#[test]
fn spec_012_r8_empty_selection_and_theme_only_omission_counts() {
    for (theme, extras) in [
        ("system", json!({})),
        ("light", json!({"account-sentinel":null})),
        (
            "dark",
            json!({"hotkey":1,"security":{"token":"omitted-secret-sentinel"}}),
        ),
    ] {
        let manifest = json!({"version":1,"format":"ztools-single-record-exports","settings":[{"file":"settings.json","fields":["theme"]}],"plugins":[]});
        let dir = fixture(&manifest, &raw());
        let mut data = extras.as_object().unwrap().clone();
        let omitted = data.len();
        data.insert("theme".into(), json!(theme));
        write_json(
            &dir.path().join("settings.json"),
            &json!({"_id":"ZTOOLS/settings-general","_rev":"1-valid","data":data}),
        );
        let report = serde_json::to_value(
            export_ztools(
                &dir.path().join("selection.json"),
                &dir.path().join("bundle.json"),
            )
            .unwrap(),
        )
        .unwrap();
        assert_eq!(report["omitted_settings_fields"], omitted);
        assert_eq!(report["input_files"], 1);
        assert_eq!(report["counts"]["settings"], 1);
    }
    let manifest =
        json!({"version":1,"format":"ztools-single-record-exports","settings":[],"plugins":[]});
    let dir = fixture(&manifest, &raw());
    let report = serde_json::to_value(
        export_ztools(
            &dir.path().join("selection.json"),
            &dir.path().join("bundle.json"),
        )
        .unwrap(),
    )
    .unwrap();
    assert_eq!(report["input_files"], 0);
    assert_eq!(report["omitted_settings_fields"], 0);
}

#[test]
fn spec_012_r8_requires_valid_revision_for_plugin_and_host() {
    let bad = [
        Value::Null,
        json!(3),
        json!(false),
        json!(""),
        json!("a b"),
        json!("a/b"),
        json!("a\nb"),
        json!("中文"),
        json!("x".repeat(129)),
    ];
    for is_host in [false, true] {
        for revision in bad.iter().map(Some).chain(std::iter::once(None)) {
            let mut manifest = selection();
            let mut record = if is_host { host() } else { raw() };
            if let Some(rev) = revision {
                record["_rev"] = rev.clone();
            } else {
                record.as_object_mut().unwrap().remove("_rev");
            }
            let dir = if is_host {
                manifest["settings"] = json!([{"file":"settings.json","fields":["theme"]}]);
                manifest["plugins"] = json!([]);
                let dir = fixture(&manifest, &raw());
                write_json(&dir.path().join("settings.json"), &record);
                dir
            } else {
                fixture(&manifest, &record)
            };
            reject(dir.path());
        }
    }
}

#[test]
fn spec_012_r8_rejects_namespace_mismatch_and_invalid_mappings_before_raw_reads() {
    for id in [
        "PLUGIN/other/prefs",
        "PLUGIN/notes/other",
        "PLUGIN/notes__dev/prefs",
        "PLUGIN/Notes/prefs",
        "ZTOOLS/settings-general",
    ] {
        let mut record = raw();
        record["_id"] = json!(id);
        reject(fixture(&selection(), &record).path());
    }
    for (field, value) in [
        ("source_plugin_id", "../notes"),
        ("target_plugin_id", "mapped-notes__dev"),
        ("target_plugin_id", "account-sentinel"),
        ("source_plugin_id", "notes__dev"),
        ("data_class", "sensitive"),
    ] {
        let mut manifest = selection();
        manifest["plugins"][0][field] = json!(value);
        manifest["plugins"][0]["documents"][0]["file"] = json!("missing.json");
        let error = reject(fixture(&manifest, &raw()).path());
        assert!(
            error.contains("offline migration:"),
            "mapping must be validated before file I/O: {error}"
        );
    }
    for duplicate_source in [false, true] {
        let mut manifest = selection();
        let mut other = manifest["plugins"][0].clone();
        other["documents"][0]["file"] = json!("missing.json");
        if duplicate_source {
            other["target_plugin_id"] = json!("other");
        } else {
            other["source_plugin_id"] = json!("other");
        }
        manifest["plugins"].as_array_mut().unwrap().push(other);
        assert!(reject(fixture(&manifest, &raw()).path()).contains("duplicate plugin mapping"));
    }
    let mut manifest = selection();
    manifest["plugins"][0]["documents"] =
        json!([{"file":"record.json","id":"prefs"},{"file":"missing.json","id":"prefs"}]);
    assert!(reject(fixture(&manifest, &raw()).path()).contains("duplicate document ID"));
}

#[test]
fn spec_012_r8_rejects_sensitive_ids_and_nested_keys_without_values() {
    for id in [
        "session-sentinel",
        "api-key",
        "login-state",
        "x/y",
        "x..y",
        "名字",
        "",
    ] {
        let mut manifest = selection();
        manifest["plugins"][0]["documents"][0]["id"] = json!(id);
        reject(fixture(&manifest, &raw()).path());
    }
    for key in [
        "accessToken",
        "password",
        "cookie",
        "account-sentinel",
        "private_key",
        "名字",
        "bad\nkey",
    ] {
        let mut record = raw();
        record["nested"] = json!([{"level":{key:"payload-sentinel"}}]);
        reject(fixture(&selection(), &record).path());
    }
}

#[test]
fn spec_012_r8_refuses_system_metadata_attachment_stubs_and_metadata_only_exports() {
    for field in [
        "_attachments",
        "_deleted",
        "_conflicts",
        "_revisions",
        "_local_seq",
        "_unknown",
    ] {
        let mut record = raw();
        record[field] = json!({"stub":true,"value":"payload-sentinel"});
        reject(fixture(&selection(), &record).path());
    }
    for record in [
        json!({"_id":"PLUGIN/notes/prefs","contentType":"image/png","length":3}),
        json!({"id":"prefs","type":"attachment","size":3}),
        json!([raw()]),
        json!(null),
        json!("payload-sentinel"),
    ] {
        reject(fixture(&selection(), &record).path());
    }
}

#[test]
fn spec_012_r8_requires_exact_selection_schema_and_all_properties() {
    let mut base = selection();
    base["settings"] = json!([{"file":"settings.json","fields":["theme"]}]);
    for (pointer, fields) in [
        ("", vec!["version", "format", "settings", "plugins"]),
        ("/settings/0", vec!["file", "fields"]),
        (
            "/plugins/0",
            vec![
                "source_plugin_id",
                "target_plugin_id",
                "data_class",
                "documents",
            ],
        ),
        ("/plugins/0/documents/0", vec!["file", "id"]),
    ] {
        for field in fields {
            let mut manifest = base.clone();
            manifest
                .pointer_mut(pointer)
                .unwrap()
                .as_object_mut()
                .unwrap()
                .remove(field);
            reject(fixture(&manifest, &raw()).path());
        }
        let mut manifest = base.clone();
        manifest.pointer_mut(pointer).unwrap()["account-sentinel"] = json!("payload-sentinel");
        reject(fixture(&manifest, &raw()).path());
    }
    for (pointer, value) in [
        ("/version", json!(2)),
        ("/format", json!("other")),
        ("/plugins/0/documents", json!([])),
        ("/settings/0/fields", json!([])),
        ("/settings/0/fields", json!(["hotkey"])),
        ("/settings/0/fields", json!(["theme", "theme"])),
        ("/settings/0/fields", json!(["theme", "hotkey"])),
        (
            "/settings",
            json!([{"file":"settings.json","fields":["theme"]},{"file":"other.json","fields":["theme"]}]),
        ),
        ("/settings", Value::Null),
        ("/plugins", Value::Null),
        ("/plugins/0/documents/0/id", json!(3)),
    ] {
        let mut manifest = base.clone();
        *manifest.pointer_mut(pointer).unwrap() = value;
        reject(fixture(&manifest, &raw()).path());
    }
}

#[test]
fn spec_012_r8_host_requires_exact_envelope_and_selected_theme() {
    let mut manifest = selection();
    manifest["plugins"] = json!([]);
    manifest["settings"] = json!([{"file":"settings.json","fields":["theme"]}]);
    let mut cases = vec![];
    for field in ["_id", "_rev", "data"] {
        let mut record = host();
        record.as_object_mut().unwrap().remove(field);
        cases.push(record);
    }
    for (field, value) in [
        ("_id", json!("ZTOOLS/other")),
        ("data", json!([])),
        ("data", json!({})),
        ("_attachments", json!({})),
        ("_deleted", json!(false)),
        ("extra", json!("payload-sentinel")),
    ] {
        let mut record = host();
        record[field] = value;
        cases.push(record);
    }
    for theme in [Value::Null, json!(1), json!({}), json!("payload-sentinel")] {
        let mut record = host();
        record["data"]["theme"] = theme;
        cases.push(record);
    }
    for record in cases {
        let dir = fixture(&manifest, &raw());
        write_json(&dir.path().join("settings.json"), &record);
        reject(dir.path());
    }
}

#[test]
fn spec_012_r8_rejects_duplicate_json_at_all_levels_and_malformed_input() {
    for (file, old, new) in [
        (
            "selection.json",
            "\"version\":1",
            "\"version\":1,\"version\":1",
        ),
        (
            "selection.json",
            "\"id\":\"prefs\"",
            "\"id\":\"prefs\",\"id\":\"prefs\"",
        ),
        (
            "selection.json",
            "\"data_class\":\"non_sensitive\"",
            "\"data_class\":\"non_sensitive\",\"data_class\":\"non_sensitive\"",
        ),
        (
            "record.json",
            "\"_rev\":\"9-upstream\"",
            "\"_rev\":\"9-upstream\",\"_rev\":\"9-upstream\"",
        ),
        ("record.json", "\"list\":[", "\"list\":0,\"list\":["),
        (
            "settings.json",
            "\"theme\":\"dark\"",
            "\"theme\":\"dark\",\"theme\":\"dark\"",
        ),
        ("settings.json", "\"token\":", "\"token\":0,\"token\":"),
    ] {
        let mut manifest = selection();
        manifest["settings"] = json!([{"file":"settings.json","fields":["theme"]}]);
        let dir = fixture(&manifest, &raw());
        let path = dir.path().join(file);
        let original = fs::read_to_string(&path).unwrap();
        assert!(original.contains(old));
        fs::write(path, original.replace(old, new)).unwrap();
        reject(dir.path());
    }
    for bytes in [b"{".as_slice(), b"\xff", b"{} {}"] {
        for file in ["selection.json", "record.json"] {
            let dir = fixture(&selection(), &raw());
            fs::write(dir.path().join(file), bytes).unwrap();
            reject(dir.path());
        }
    }
}

#[test]
fn spec_012_r8_refuses_nonportable_paths_and_duplicate_or_self_references() {
    for file in [
        "",
        ".",
        "..",
        "../record.json",
        "a..b.json",
        "/record.json",
        "sub/record.json",
        "sub\\record.json",
        "C:record.json",
        "C:\\record.json",
        "a\nb.json",
        "名字.json",
        "record.json.",
        "record.json ",
        "NUL",
        "NUL .json",
        "COM1 .json",
        "lpt9 .txt",
        "con.json",
        "PrN.txt",
        "AUX.json",
        "COM1.json",
        "lpt9.json",
        "CONIN$.json",
        "CONOUT$.json",
        "record?.json",
        "record*.json",
        "a|b.json",
        "a<b.json",
        "a>b.json",
        "a\"b.json",
        "selection.json",
        "SELECTION.JSON",
    ] {
        let mut manifest = selection();
        manifest["plugins"][0]["documents"][0]["file"] = json!(file);
        let error = reject(fixture(&manifest, &raw()).path());
        assert!(
            error.contains("offline migration:"),
            "must refuse before I/O for {file:?}: {error}"
        );
    }
    for alias in ["record.json", "RECORD.JSON"] {
        let mut manifest = selection();
        manifest["plugins"][0]["documents"]
            .as_array_mut()
            .unwrap()
            .push(json!({"file":alias,"id":"other"}));
        reject(fixture(&manifest, &raw()).path());
        let mut manifest = selection();
        manifest["settings"] = json!([{"file":alias,"fields":["theme"]}]);
        reject(fixture(&manifest, &raw()).path());
    }
}

#[test]
fn spec_012_r8_protects_existing_outputs_and_sources() {
    let dir = fixture(&selection(), &raw());
    let output = dir.path().join("existing.json");
    fs::write(&output, b"existing-output-sentinel").unwrap();
    let before = input_bytes(dir.path());
    for target in [
        "existing.json",
        "selection.json",
        "record.json",
        "settings.json",
    ] {
        assert!(
            export_ztools(&dir.path().join("selection.json"), &dir.path().join(target)).is_err()
        );
        assert_eq!(before, input_bytes(dir.path()));
    }
    assert!(export_ztools(
        &dir.path().join("selection.json"),
        &dir.path().join("missing/bundle.json")
    )
    .is_err());
    assert_eq!(before, input_bytes(dir.path()));
}

#[cfg(unix)]
#[test]
fn spec_012_r8_refuses_leaf_links_special_files_and_allows_canonical_parent() {
    use std::os::unix::{fs::symlink, net::UnixListener};
    for leaf in ["selection.json", "record.json", "settings.json"] {
        for link in ["symbolic", "hard"] {
            let mut manifest = selection();
            manifest["settings"] = json!([{"file":"settings.json","fields":["theme"]}]);
            let dir = fixture(&manifest, &raw());
            let selected = dir.path().join(leaf);
            let real = dir.path().join("real.json");
            fs::rename(&selected, &real).unwrap();
            if link == "symbolic" {
                symlink(&real, &selected).unwrap();
            } else {
                fs::hard_link(&real, &selected).unwrap();
            }
            reject(dir.path());
        }
    }
    for directory in [false, true] {
        let dir = fixture(&selection(), &raw());
        let leaf = dir.path().join("record.json");
        fs::remove_file(&leaf).unwrap();
        let _listener = if directory {
            fs::create_dir(&leaf).unwrap();
            None
        } else {
            Some(UnixListener::bind(&leaf).unwrap())
        };
        assert!(export_ztools(
            &dir.path().join("selection.json"),
            &dir.path().join("never-created.json")
        )
        .is_err());
        assert!(!dir.path().join("never-created.json").exists());
    }
    let dir = fixture(&selection(), &raw());
    let output = dir.path().join("bundle.json");
    symlink(dir.path().join("absent.json"), &output).unwrap();
    assert!(export_ztools(&dir.path().join("selection.json"), &output).is_err());
    assert!(fs::symlink_metadata(&output)
        .unwrap()
        .file_type()
        .is_symlink());
    fs::remove_file(&output).unwrap();
    let parent = TempDir::new().unwrap();
    let alias = parent.path().join("parent-alias");
    symlink(dir.path(), &alias).unwrap();
    export_ztools(&alias.join("selection.json"), &alias.join("bundle.json")).unwrap();
    assert!(output.is_file());
}

#[test]
fn spec_012_r8_bounds_raw_selection_and_combined_input_bytes() {
    let dir = fixture(&selection(), &raw());
    let mut exact = serde_json::to_vec(&raw()).unwrap();
    exact.resize(MAX_RAW, b' ');
    fs::write(dir.path().join("record.json"), &exact).unwrap();
    export_ztools(
        &dir.path().join("selection.json"),
        &dir.path().join("exact.json"),
    )
    .unwrap();
    exact.push(b' ');
    fs::write(dir.path().join("record.json"), exact).unwrap();
    reject(dir.path());
    let dir = fixture(&selection(), &raw());
    let file = fs::File::create(dir.path().join("selection.json")).unwrap();
    file.set_len((MAX_INPUT + 1) as u64).unwrap();
    reject(dir.path());

    let mut manifest = selection();
    manifest["plugins"][0]["documents"] = Value::Array(
        (0..63)
            .map(|n| json!({"file":format!("record-{n}.json"),"id":format!("item-{n}")}))
            .collect(),
    );
    let dir = fixture(&manifest, &raw());
    for n in 0..63 {
        let mut bytes = serde_json::to_vec(
            &json!({"_id":format!("PLUGIN/notes/item-{n}"),"_rev":"1-ok","text":"small"}),
        )
        .unwrap();
        bytes.resize(MAX_RAW, b' ');
        fs::write(dir.path().join(format!("record-{n}.json")), bytes).unwrap();
    }
    let mut manifest_bytes = serde_json::to_vec(&manifest).unwrap();
    manifest_bytes.resize(MAX_RAW, b' ');
    fs::write(dir.path().join("selection.json"), &manifest_bytes).unwrap();
    export_ztools(
        &dir.path().join("selection.json"),
        &dir.path().join("exact-total.json"),
    )
    .unwrap();
    manifest_bytes.push(b' ');
    fs::write(dir.path().join("selection.json"), manifest_bytes).unwrap();
    reject(dir.path());
}

#[test]
fn spec_012_r8_retains_r6_stored_size_and_nesting_limits() {
    let mut record = json!({"_id":"PLUGIN/notes/prefs","_rev":"r","text":""});
    let overhead = serde_json::to_vec(&record).unwrap().len();
    record["text"] = json!("x".repeat(MAX_RAW - overhead));
    assert_eq!(serde_json::to_vec(&record).unwrap().len(), MAX_RAW);
    let dir = fixture(&selection(), &record);
    assert!(reject(dir.path()).contains("stored document exceeds 256 KiB"));
    let mut nested = json!("payload-sentinel");
    for _ in 0..34 {
        nested = json!({"next":nested});
    }
    let mut record = raw();
    record["nested"] = nested;
    assert!(reject(fixture(&selection(), &record).path()).contains("nesting limit"));
}

#[test]
fn spec_012_r8_bounds_total_records_and_mappings_before_opening_inputs() {
    let mut manifest = selection();
    manifest["plugins"][0]["documents"] = Value::Array(
        (0..999)
            .map(|n| json!({"file":format!("record-{n}.json"),"id":format!("item-{n}")}))
            .collect(),
    );
    let dir = fixture(&manifest, &raw());
    for n in 0..999 {
        write_json(
            &dir.path().join(format!("record-{n}.json")),
            &json!({"_id":format!("PLUGIN/notes/item-{n}"),"_rev":"1-ok","n":n}),
        );
    }
    let report = serde_json::to_value(
        export_ztools(
            &dir.path().join("selection.json"),
            &dir.path().join("exact-count.json"),
        )
        .unwrap(),
    )
    .unwrap();
    assert_eq!(report["counts"]["documents"], 999);
    manifest["plugins"][0]["documents"]
        .as_array_mut()
        .unwrap()
        .push(json!({"file":"missing.json","id":"extra"}));
    write_json(&dir.path().join("selection.json"), &manifest);
    assert!(reject(dir.path()).contains("1000"));
    manifest["plugins"][0]["documents"]
        .as_array_mut()
        .unwrap()
        .pop();
    manifest["settings"] = json!([{"file":"missing.json","fields":["theme"]}]);
    write_json(&dir.path().join("selection.json"), &manifest);
    assert!(reject(dir.path()).contains("1000"));
    manifest["settings"] = json!([]);
    manifest["plugins"] = Value::Array((0..501).map(|n| json!({"source_plugin_id":format!("source-{n}"),"target_plugin_id":format!("target-{n}"),"data_class":"non_sensitive","documents":[{"file":format!("missing-{n}.json"),"id":"item"}]})).collect());
    write_json(&dir.path().join("selection.json"), &manifest);
    assert!(reject(dir.path()).contains("1000"));
}
