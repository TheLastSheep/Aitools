//! SPEC-012-R5: source-preserving, offline legacy preflight/import (synthetic fixtures only).

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use serde_json::{json, Value};
use sha2::{Digest, Sha256};

fn fixture(parent: &Path, name: &str, alias: &str) -> PathBuf {
    let dir = parent.join(name);
    fs::create_dir_all(dir.join("assets/nested")).unwrap();
    fs::write(
        dir.join("plugin.json"),
        serde_json::to_vec_pretty(&json!({
            "name": name, "version": "1.0.0", "main": "index.html",
            "preload": "preload.js", "logo": "assets/logo.svg",
            "features": [{"code": "original.command", "cmds": ["hello"]}]
        }))
        .unwrap(),
    )
    .unwrap();
    fs::write(
        dir.join("index.html"),
        format!("<script>window.{alias}.onPluginEnter(() => {{}})</script>\n"),
    )
    .unwrap();
    fs::write(
        dir.join("preload.js"),
        format!("// never execute\nwindow.{alias}.db.get('sample');\n"),
    )
    .unwrap();
    fs::write(
        dir.join("assets/logo.svg"),
        b"<svg xmlns=\"http://www.w3.org/2000/svg\"/>",
    )
    .unwrap();
    fs::write(dir.join("assets/nested/binary.bin"), [0, 255, 13, 10, 42]).unwrap();
    dir
}

fn cli(home: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_aitools"))
        .args(args)
        .env("HOME", home)
        .env("XDG_CONFIG_HOME", home.join("config"))
        .env("XDG_DATA_HOME", home.join("data"))
        .output()
        .unwrap()
}

fn inspect(home: &Path, source: &Path) -> Value {
    let out = cli(
        home,
        &["plugin", "inspect-legacy", source.to_str().unwrap()],
    );
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).unwrap()
}

fn import(home: &Path, source: &Path, target: &Path) -> Output {
    cli(
        home,
        &[
            "plugin",
            "import-legacy",
            source.to_str().unwrap(),
            "--out",
            target.to_str().unwrap(),
        ],
    )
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

fn change_manifest(dir: &Path, key: &str, value: Value) {
    let file = dir.join("plugin.json");
    let mut manifest: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    manifest[key] = value;
    fs::write(file, serde_json::to_vec(&manifest).unwrap()).unwrap();
}

fn refused(home: &Path, source: &Path, target: &Path, message: &str) {
    let out = import(home, source, target);
    assert!(!out.status.success());
    assert!(
        String::from_utf8_lossy(&out.stderr).contains(message),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn spec_012_r5_preserves_source_hashes_and_both_alias_fixtures_load_as_v1() {
    let tmp = tempfile::tempdir().unwrap();
    for alias in ["ztools", "utools"] {
        let source = fixture(tmp.path(), alias, alias);
        let before = hashes(&source);
        let preflight = inspect(tmp.path(), &source);
        assert_eq!(preflight["entries"][0]["manifest_loadable"], true);
        assert_eq!(preflight["entries"][0]["importable"], true);
        assert_eq!(preflight["runtime_compatibility_verified"], false);
        assert!(preflight["warnings"]
            .to_string()
            .contains("static inspection"));
        assert!(preflight["entries"][0]["risks"]
            .to_string()
            .contains("preload"));
        let target = tmp.path().join(format!("import-{alias}"));
        let out = import(tmp.path(), &source, &target);
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        let report: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(report["requires_rescan"], true);
        assert_eq!(report["registered"], false);
        assert_eq!(report["executed"], false);
        assert_eq!(report["configuration_migrated"], false);
        assert_eq!(report["user_data_migrated"], false);
        assert_eq!(before, hashes(&source));
        assert_eq!(before, hashes(&target));
        assert!(!target.join("aitools.manifest.json").exists());
        assert!(!target.join("SKILL.md").exists());
        let loaded = aitools_core::load_plugin_dir(&target).unwrap();
        assert_eq!(loaded.manifest_file, "plugin.json");
        assert_eq!(loaded.v1.unwrap().features[0].code, "original.command");
        assert_eq!(loaded.preload.as_deref(), Some("preload.js"));
    }
}

#[test]
fn spec_012_r5_preserves_local_dot_paths_and_bom_manifest() {
    let tmp = tempfile::tempdir().unwrap();
    let source = fixture(tmp.path(), "source", "ztools");
    change_manifest(&source, "main", json!("./index.html"));
    change_manifest(&source, "preload", json!("./preload.js"));
    change_manifest(&source, "logo", json!("./assets/logo.svg"));
    let mut bom = vec![0xef, 0xbb, 0xbf];
    bom.extend(fs::read(source.join("plugin.json")).unwrap());
    fs::write(source.join("plugin.json"), bom).unwrap();
    let before = hashes(&source);
    let target = tmp.path().join("out");
    let out = import(tmp.path(), &source, &target);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(before, hashes(&target));
    assert_eq!(before, hashes(&source));
    assert_eq!(
        aitools_core::load_plugin_dir(&target)
            .unwrap()
            .main
            .as_deref(),
        Some("./index.html")
    );
}

#[test]
fn spec_012_r5_existing_destination_is_never_overwritten() {
    let tmp = tempfile::tempdir().unwrap();
    let source = fixture(tmp.path(), "source", "utools");
    let target = tmp.path().join("existing");
    fs::create_dir(&target).unwrap();
    fs::write(target.join("sentinel"), b"keep").unwrap();
    refused(tmp.path(), &source, &target, "exist");
    assert_eq!(fs::read(target.join("sentinel")).unwrap(), b"keep");
    assert!(!target.join("plugin.json").exists());
    let file = tmp.path().join("file");
    fs::write(&file, b"keep file").unwrap();
    refused(tmp.path(), &source, &file, "exist");
    assert_eq!(fs::read(file).unwrap(), b"keep file");
}

#[test]
fn spec_012_r5_rejects_overlapping_and_missing_parent_destinations() {
    let tmp = tempfile::tempdir().unwrap();
    let source = fixture(tmp.path(), "source", "ztools");
    let before = hashes(&source);
    refused(tmp.path(), &source, &source, "overlap");
    refused(tmp.path(), &source, &source.join("new"), "overlap");
    refused(tmp.path(), &source, &source.join("assets/new"), "overlap");
    refused(
        tmp.path(),
        &source,
        &tmp.path().join("missing/new"),
        "parent",
    );
    assert_eq!(before, hashes(&source));
    assert!(!tmp.path().join("missing").exists());
}

#[test]
fn spec_012_r5_rejects_escaping_missing_and_development_entrypoints() {
    let tmp = tempfile::tempdir().unwrap();
    fs::write(tmp.path().join("outside.svg"), b"outside").unwrap();
    for (i, (key, value)) in [
        ("main", json!("../outside.svg")),
        ("preload", json!("../outside.svg")),
        ("logo", json!("../outside.svg")),
        ("main", json!("https://example.invalid/main.html")),
        ("main", json!("C:\\outside.html")),
        ("preload", json!("missing.js")),
        ("main", json!("missing.html")),
        ("logo", json!("missing.svg")),
        ("development", json!({"main": "../outside.svg"})),
        (
            "features",
            json!([{"code":"x","cmds":["x"],"icon":"../outside.svg"}]),
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let source = fixture(tmp.path(), &format!("source-{i}"), "utools");
        change_manifest(&source, key, value);
        let target = tmp.path().join(format!("out-{i}"));
        refused(tmp.path(), &source, &target, "entrypoint");
        assert!(!target.exists());
        assert_eq!(
            inspect(tmp.path(), &source)["entries"][0]["importable"],
            false
        );
    }
}

#[test]
fn spec_012_r5a_inactive_development_url_warns_but_active_url_is_refused() {
    let tmp = tempfile::tempdir().unwrap();
    let source = fixture(tmp.path(), "source", "utools");
    change_manifest(
        &source,
        "development",
        json!({"main":"http://localhost:5173"}),
    );
    let report = inspect(tmp.path(), &source);
    assert_eq!(report["entries"][0]["importable"], true, "{report}");
    assert!(report["entries"][0]["risks"]
        .to_string()
        .contains("inactive"));
    change_manifest(&source, "main", Value::Null);
    refused(tmp.path(), &source, &tmp.path().join("out"), "entrypoint");
}

#[test]
fn spec_012_r5_rejects_dual_manifests_and_missing_entrypoints() {
    let tmp = tempfile::tempdir().unwrap();
    let source = fixture(tmp.path(), "source", "utools");
    fs::write(source.join("aitools.manifest.json"), b"{}").unwrap();
    let out = tmp.path().join("out");
    refused(tmp.path(), &source, &out, "ambiguous");
    fs::remove_file(source.join("aitools.manifest.json")).unwrap();
    change_manifest(&source, "main", Value::Null);
    change_manifest(&source, "preload", Value::Null);
    refused(tmp.path(), &source, &out, "entrypoint");
    assert!(!out.exists());
}

#[test]
fn spec_012_r5_reports_all_archives_unknowns_and_bad_manifests() {
    let tmp = tempfile::tempdir().unwrap();
    let collection = tmp.path().join("collection");
    fs::create_dir(&collection).unwrap();
    fixture(&collection, "good", "ztools");
    for extension in ["asar", "upx", "atp"] {
        fs::write(
            collection.join(format!("archive.{extension}")),
            b"not an archive",
        )
        .unwrap();
    }
    fs::write(collection.join("unknown.bin"), b"unknown").unwrap();
    for name in ["bad-a", "bad-b"] {
        let dir = fixture(&collection, name, "utools");
        fs::write(dir.join("plugin.json"), b"{broken").unwrap();
    }
    let before = hashes(&collection);
    let report = inspect(tmp.path(), &collection);
    assert_eq!(report["source_kind"], "collection");
    let entries = report["entries"].as_array().unwrap();
    assert_eq!(entries.len(), 7);
    // `.upx` has no upstream zTools implementation evidence and stays unsupported.
    assert!(entries
        .iter()
        .any(|entry| entry["kind"] == "unsupported_upx"));
    let upx = collection.join("archive.upx");
    assert_eq!(
        inspect(tmp.path(), &upx)["entries"][0]["kind"],
        "unsupported_upx"
    );
    refused(tmp.path(), &upx, &tmp.path().join("out"), "unsupported");
    // `.atp` is a recognized aitools pack kind now, but this fixture is not a pack:
    // it must still be refused without writing an output directory.
    let atp = collection.join("archive.atp");
    assert_eq!(inspect(tmp.path(), &atp)["entries"][0]["kind"], "atp");
    assert_eq!(inspect(tmp.path(), &atp)["entries"][0]["importable"], false);
    refused(tmp.path(), &atp, &tmp.path().join("out"), "ZIP");
    assert_eq!(
        entries.iter().filter(|e| e["importable"] == true).count(),
        1
    );
    assert!(report["errors"].as_array().unwrap().len() >= 6);
    assert_eq!(before, hashes(&collection));
}

#[test]
fn spec_012_r5_native_addons_warn_without_executing_or_reading_user_databases() {
    let tmp = tempfile::tempdir().unwrap();
    let source = fixture(tmp.path(), "source", "utools");
    fs::write(source.join("assets/native.node"), b"unloadable native code").unwrap();
    for name in [".aitools", ".ztools", "config", "data"] {
        fs::create_dir(tmp.path().join(name)).unwrap();
        fs::write(
            tmp.path().join(name).join("preferences.json"),
            b"invalid config",
        )
        .unwrap();
        fs::write(tmp.path().join(name).join("data.mdb"), b"invalid database").unwrap();
    }
    let before = hashes(tmp.path());
    let report = inspect(tmp.path(), &source);
    assert_eq!(before, hashes(tmp.path()));
    assert_eq!(report["configuration_migrated"], false);
    assert_eq!(report["user_data_migrated"], false);
    assert!(report["entries"][0]["risks"]
        .to_string()
        .contains("native.node"));
    let out = import(tmp.path(), &source, &tmp.path().join("imported"));
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    for name in [".aitools", ".ztools", "config", "data"] {
        assert_eq!(
            fs::read(tmp.path().join(name).join("data.mdb")).unwrap(),
            b"invalid database"
        );
    }
}

#[test]
fn spec_012_r5_bounds_total_bytes_and_depth_before_creating_destination() {
    let tmp = tempfile::tempdir().unwrap();
    let source = fixture(tmp.path(), "source", "utools");
    let huge = source.join("assets/huge");
    fs::File::create(&huge)
        .unwrap()
        .set_len(256 * 1024 * 1024 + 1)
        .unwrap();
    let target = tmp.path().join("out");
    refused(tmp.path(), &source, &target, "byte limit");
    assert!(!target.exists());
    assert!(inspect(tmp.path(), &source)["errors"]
        .to_string()
        .contains("byte limit"));
    fs::remove_file(huge).unwrap();
    let deep = (0..40).fold(source.clone(), |path, _| path.join("deep"));
    fs::create_dir_all(deep).unwrap();
    refused(tmp.path(), &source, &target, "depth limit");
    assert!(!target.exists());
}

#[cfg(unix)]
#[test]
fn spec_012_r5_rejects_symlinks_special_files_and_canonical_destination_aliases() {
    use std::os::unix::fs::symlink;
    use std::os::unix::net::UnixListener;
    let tmp = tempfile::tempdir().unwrap();
    let source = fixture(tmp.path(), "source", "utools");
    let target = tmp.path().join("out");
    let root_link = tmp.path().join("root-link");
    symlink(&source, &root_link).unwrap();
    refused(tmp.path(), &root_link, &target, "symbolic link");
    refused(tmp.path(), &root_link.join("."), &target, "symbolic link");
    refused(tmp.path(), &source, &root_link.join("out"), "overlap");
    symlink(source.join("index.html"), source.join("assets/link")).unwrap();
    refused(tmp.path(), &source, &target, "symbolic link");
    fs::remove_file(source.join("assets/link")).unwrap();
    symlink(tmp.path().join("missing"), source.join("assets/dangling")).unwrap();
    refused(tmp.path(), &source, &target, "symbolic link");
    fs::remove_file(source.join("assets/dangling")).unwrap();
    let _socket = UnixListener::bind(source.join("assets/socket")).unwrap();
    refused(tmp.path(), &source, &target, "special file");
    assert!(!target.exists());
}
