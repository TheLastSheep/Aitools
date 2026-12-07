//! SPEC-012-R8: native-shaped zTools exports, explicitly selected, sandbox-only CLI.

use std::{collections::BTreeMap, fs, path::Path, process::Command};

use aitools_core::StorageEngine;
use serde_json::{json, Value};

const PRIVATE: &str = "PRIVATE_ZTOOLS_FIXTURE_BODY";

fn run(home: &Path, args: &[&str], succeeds: bool) -> Value {
    let out = Command::new(env!("CARGO_BIN_EXE_aitools"))
        .args(args)
        .env("HOME", home)
        .env("XDG_CONFIG_HOME", home.join("config"))
        .env("XDG_DATA_HOME", home.join("data"))
        .output()
        .unwrap();
    for stream in [&out.stdout, &out.stderr] {
        let text = String::from_utf8_lossy(stream);
        for value in [
            PRIVATE,
            "PRIVATE_ZTOOLS_NATIVE_NOTE",
            "\"dark\"",
            "PLUGIN/notes",
        ] {
            assert!(
                !text.contains(value),
                "CLI leaked a selected value or namespace"
            );
        }
    }
    assert_eq!(
        out.status.success(),
        succeeds,
        "{args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    if succeeds {
        let report: Value = serde_json::from_slice(&out.stdout).unwrap();
        let mut expected = match args[1] {
            "export-ztools" => vec![
                "version",
                "payload_sha256",
                "payload_bytes",
                "counts",
                "review_required",
                "adapter",
                "input_files",
                "omitted_settings_fields",
                "attachments_supported",
            ],
            "preview" => vec![
                "version",
                "fingerprint",
                "current_generation",
                "previous_generation",
                "counts",
                "additions",
                "identical",
                "conflicts",
                "review_required",
            ],
            _ => vec![
                "version",
                "current_generation",
                "previous_generation",
                "counts",
                "changed",
                "review_required",
            ],
        };
        expected.sort();
        let mut actual: Vec<_> = report
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        actual.sort();
        assert_eq!(actual, expected, "reports must not add payload fields");
        report
    } else {
        Value::Null
    }
}

fn files(root: &Path) -> BTreeMap<String, Vec<u8>> {
    fn visit(root: &Path, dir: &Path, out: &mut BTreeMap<String, Vec<u8>>) {
        for item in fs::read_dir(dir).unwrap() {
            let item = item.unwrap();
            let path = item.path();
            if path.is_dir() {
                visit(root, &path, out);
            } else {
                out.insert(
                    path.strip_prefix(root).unwrap().to_string_lossy().into(),
                    fs::read(path).unwrap(),
                );
            }
        }
    }
    let mut out = BTreeMap::new();
    visit(root, root, &mut out);
    out
}

fn write_json(path: &Path, value: &Value) {
    fs::write(path, serde_json::to_vec_pretty(value).unwrap()).unwrap();
}

fn fixture(root: &Path) {
    fs::create_dir(root).unwrap();
    write_json(
        &root.join("settings.json"),
        &json!({"_id":"ZTOOLS/settings-general", "_rev":"3-host",
            "data":{"theme":"dark", "globalShortcut":"Alt+Space", "apiKey":PRIVATE}}),
    );
    write_json(
        &root.join("prefs.json"),
        &json!({"_id":"PLUGIN/notes__dev/prefs", "_rev":"7-upstream",
            "value":{"text":PRIVATE,"nested":[1,true,null]}}),
    );
    write_json(
        &root.join("note.json"),
        &json!({"_id":"PLUGIN/notes/note", "_rev":"9-prod", "text":"PRIVATE_ZTOOLS_NATIVE_NOTE"}),
    );
    write_json(
        &root.join("selection.json"),
        &json!({"version":1,"format":"ztools-single-record-exports",
        "settings":[{"file":"settings.json","fields":["theme"]}],
        "plugins":[
            {"source_plugin_id":"notes__dev","target_plugin_id":"renamed__dev",
             "data_class":"non_sensitive","documents":[{"file":"prefs.json","id":"prefs"}]},
            {"source_plugin_id":"notes","target_plugin_id":"renamed",
             "data_class":"non_sensitive","documents":[{"file":"note.json","id":"note"}]}
        ]}),
    );
}

#[test]
fn spec_012_r8_cli_native_export_sandbox_backup_rollback_and_readback() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path();
    let inputs = home.join("exports");
    fixture(&inputs);
    let source_before = files(&inputs);
    // Invalid stand-ins detect writes to common profile paths; this is not a syscall-read audit.
    for name in [".ztools", ".aitools", "config", "data"] {
        fs::create_dir(home.join(name)).unwrap();
        fs::write(home.join(name).join("data.mdb"), b"not a database").unwrap();
    }
    let bundle = home.join("bundle.json");
    let sandbox = home.join("sandbox");
    let selection = inputs.join("selection.json");
    let exported = run(
        home,
        &[
            "migration",
            "export-ztools",
            selection.to_str().unwrap(),
            "--out",
            bundle.to_str().unwrap(),
        ],
        true,
    );
    assert_eq!(exported["adapter"], "ztools-single-record-exports");
    assert_eq!(exported["input_files"], 3);
    assert_eq!(exported["omitted_settings_fields"], 2);
    assert_eq!(exported["attachments_supported"], false);
    assert_eq!(
        exported["counts"],
        json!({"settings":1,"plugins":2,"documents":2,"attachments":0})
    );
    let contents: Value = serde_json::from_slice(&fs::read(&bundle).unwrap()).unwrap();
    assert_eq!(contents["payload"]["source"], "ztools");
    assert_eq!(contents["payload"]["settings"], json!({"theme":"dark"}));
    assert_eq!(
        contents["payload"]["plugins"][0]["documents"][0]["value"],
        json!({"value":{"text":PRIVATE,"nested":[1,true,null]}})
    );
    assert_eq!(
        contents["payload"]["plugins"][0]["documents"][0]["source_rev"],
        "7-upstream"
    );
    let initial = run(
        home,
        &[
            "migration",
            "init-sandbox",
            "--out",
            sandbox.to_str().unwrap(),
        ],
        true,
    );
    let baseline = files(&sandbox);
    let preview = run(
        home,
        &[
            "migration",
            "preview",
            bundle.to_str().unwrap(),
            "--sandbox",
            sandbox.to_str().unwrap(),
        ],
        true,
    );
    assert_eq!(
        files(&sandbox),
        baseline,
        "preview must preserve all sandbox bytes"
    );
    let applied = run(
        home,
        &[
            "migration",
            "apply",
            bundle.to_str().unwrap(),
            "--sandbox",
            sandbox.to_str().unwrap(),
            "--expect",
            preview["fingerprint"].as_str().unwrap(),
        ],
        true,
    );
    assert_eq!(
        applied["previous_generation"],
        initial["current_generation"]
    );
    let gen = sandbox
        .join("generations")
        .join(applied["current_generation"].as_str().unwrap());
    // Open only a disposable copy. Opening the sealed original could alter it.
    let readback = home.join("readback");
    fs::create_dir(&readback).unwrap();
    for item in fs::read_dir(gen.join("db")).unwrap() {
        let item = item.unwrap();
        fs::copy(item.path(), readback.join(item.file_name())).unwrap();
    }
    let db = StorageEngine::open(&readback).unwrap();
    let doc = db.get_doc("renamed__dev", "prefs").unwrap().unwrap();
    assert_eq!(
        doc.data,
        json!({"value":{"text":PRIVATE,"nested":[1,true,null]}})
    );
    assert_ne!(doc.rev.as_deref(), Some("7-upstream"));
    assert!(db.get_doc("renamed", "prefs").unwrap().is_none());
    assert_eq!(
        db.get_doc("renamed", "note").unwrap().unwrap().data,
        json!({"text":"PRIVATE_ZTOOLS_NATIVE_NOTE"})
    );
    drop(db);
    let after_apply = files(&sandbox);
    for (file, bytes) in &baseline {
        if file != "CURRENT" {
            assert_eq!(
                after_apply.get(file),
                Some(bytes),
                "apply changed the prior generation: {file}"
            );
        }
    }
    let rolled = run(
        home,
        &[
            "migration",
            "rollback",
            "--sandbox",
            sandbox.to_str().unwrap(),
            "--expect",
            applied["current_generation"].as_str().unwrap(),
        ],
        true,
    );
    assert_eq!(rolled["current_generation"], initial["current_generation"]);
    let after_rollback = files(&sandbox);
    assert_eq!(after_rollback.get("CURRENT"), baseline.get("CURRENT"));
    for (file, bytes) in after_apply {
        if file != "CURRENT" {
            assert_eq!(
                after_rollback.get(&file),
                Some(&bytes),
                "retained backup changed: {file}"
            );
        }
    }
    assert_eq!(files(&inputs), source_before);
    for name in [".ztools", ".aitools", "config", "data"] {
        assert_eq!(
            files(&home.join(name)),
            BTreeMap::from([("data.mdb".into(), b"not a database".to_vec())])
        );
    }
}

#[test]
fn spec_012_r8_cli_refuses_native_attachment_and_preserves_existing_output() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path();
    let inputs = home.join("exports");
    fixture(&inputs);
    let selection = inputs.join("selection.json");
    let out = home.join("bundle.json");
    fs::write(&out, b"keep existing bundle").unwrap();
    let before = files(home);
    run(
        home,
        &[
            "migration",
            "export-ztools",
            selection.to_str().unwrap(),
            "--out",
            out.to_str().unwrap(),
        ],
        false,
    );
    assert_eq!(files(home), before);
    let other = home.join("new.json");
    write_json(
        &inputs.join("prefs.json"),
        &json!({
            "_id":"PLUGIN/notes__dev/prefs", "type":"application/octet-stream",
            "length":4,"md5":"fixture","digest":"md5-fixture","name":"default","revpos":1
        }),
    );
    let before = files(home);
    run(
        home,
        &[
            "migration",
            "export-ztools",
            selection.to_str().unwrap(),
            "--out",
            other.to_str().unwrap(),
        ],
        false,
    );
    assert_eq!(files(home), before);
    write_json(
        &inputs.join("prefs.json"),
        &json!({
            "_id":"PLUGIN/notes__dev/prefs", "_rev":"1-upstream",
            "_attachments":{"default":{"stub":true,"digest":"md5-fixture","length":4}}
        }),
    );
    let before = files(home);
    run(
        home,
        &[
            "migration",
            "export-ztools",
            selection.to_str().unwrap(),
            "--out",
            other.to_str().unwrap(),
        ],
        false,
    );
    assert_eq!(files(home), before);
}

#[test]
fn spec_012_r8_cli_preserves_native_f64_bits_through_export_and_database() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path();
    let selection = home.join("selection.json");
    write_json(
        &selection,
        &json!({"version":1,"format":"ztools-single-record-exports","settings":[],
        "plugins":[{"source_plugin_id":"demo","target_plugin_id":"demo","data_class":"non_sensitive",
        "documents":[{"file":"numbers.json","id":"prefs"}]}]}),
    );
    // Native JSON number spellings: do not pass these through the decoder before export.
    let raw = br#"{"_id":"PLUGIN/demo/prefs","_rev":"1-native","value":{"samples":[0.9150336434099469,-0.9150336434099469,1.2345678901234567e-100,5e-324,1.7976931348623157e308]}}"#;
    fs::write(home.join("numbers.json"), raw).unwrap();
    let expected = [
        0.9150336434099469_f64,
        -0.9150336434099469,
        1.2345678901234567e-100,
        5e-324,
        1.7976931348623157e308,
    ];
    let bits = |value: &Value| -> Vec<u64> {
        value
            .as_array()
            .unwrap()
            .iter()
            .map(|n| n.as_f64().unwrap().to_bits())
            .collect()
    };
    let expected_bits: Vec<_> = expected.iter().map(|n| n.to_bits()).collect();
    let bundle = home.join("bundle.json");
    run(
        home,
        &[
            "migration",
            "export-ztools",
            selection.to_str().unwrap(),
            "--out",
            bundle.to_str().unwrap(),
        ],
        true,
    );
    let encoded: Value = serde_json::from_slice(&fs::read(&bundle).unwrap()).unwrap();
    assert_eq!(
        bits(&encoded["payload"]["plugins"][0]["documents"][0]["value"]["value"]["samples"]),
        expected_bits,
        "native decimal values changed during export"
    );
    let sandbox = home.join("sandbox");
    run(
        home,
        &[
            "migration",
            "init-sandbox",
            "--out",
            sandbox.to_str().unwrap(),
        ],
        true,
    );
    let preview = run(
        home,
        &[
            "migration",
            "preview",
            bundle.to_str().unwrap(),
            "--sandbox",
            sandbox.to_str().unwrap(),
        ],
        true,
    );
    let applied = run(
        home,
        &[
            "migration",
            "apply",
            bundle.to_str().unwrap(),
            "--sandbox",
            sandbox.to_str().unwrap(),
            "--expect",
            preview["fingerprint"].as_str().unwrap(),
        ],
        true,
    );
    let generation = sandbox
        .join("generations")
        .join(applied["current_generation"].as_str().unwrap());
    let readback = home.join("readback");
    fs::create_dir(&readback).unwrap();
    for item in fs::read_dir(generation.join("db")).unwrap() {
        let item = item.unwrap();
        fs::copy(item.path(), readback.join(item.file_name())).unwrap();
    }
    let db = StorageEngine::open(&readback).unwrap();
    let doc = db.get_doc("demo", "prefs").unwrap().unwrap();
    assert_eq!(
        bits(&doc.data["value"]["samples"]),
        expected_bits,
        "sandbox persistence changed numeric values"
    );
    assert_eq!(fs::read(home.join("numbers.json")).unwrap(), raw);
}

#[test]
fn spec_012_r8_cli_refuses_both_cross_development_mappings() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path();
    let inputs = home.join("exports");
    fixture(&inputs);
    let selection = inputs.join("selection.json");
    let original: Value = serde_json::from_slice(&fs::read(&selection).unwrap()).unwrap();
    for (index, target) in [(0, "another"), (1, "another__dev")] {
        let mut changed = original.clone();
        changed["plugins"][index]["target_plugin_id"] = json!(target);
        write_json(&selection, &changed);
        let before = files(home);
        run(
            home,
            &[
                "migration",
                "export-ztools",
                selection.to_str().unwrap(),
                "--out",
                home.join("refused.json").to_str().unwrap(),
            ],
            false,
        );
        assert_eq!(files(home), before);
    }
}

#[test]
fn spec_012_r8_cli_requires_explicit_selection_and_output() {
    let home = tempfile::tempdir().unwrap();
    for args in [
        vec!["migration", "export-ztools"],
        vec!["migration", "export-ztools", "selection.json"],
    ] {
        run(home.path(), &args, false);
    }
    assert!(files(home.path()).is_empty());
}
