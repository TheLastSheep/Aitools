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
    // UPX stays unsupported without a locally verified format contract/sample.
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
fn spec_012_r7a_upx_upxs_case_insensitive_refusal() {
    let tmp = tempfile::tempdir().unwrap();
    let collection = tmp.path().join("collection");
    fs::create_dir(&collection).unwrap();
    // UPXS comes first so the pre-implementation red identifies the missing kind.
    for (extension, expected) in [
        ("upxs", "unsupported_upxs"),
        ("UPXS", "unsupported_upxs"),
        ("UpXs", "unsupported_upxs"),
        ("upx", "unsupported_upx"),
        ("UPX", "unsupported_upx"),
        ("UpX", "unsupported_upx"),
    ] {
        let source = collection.join(format!("fixture.{extension}"));
        fs::write(&source, b"opaque synthetic input; never execute").unwrap();
        let before = Sha256::digest(fs::read(&source).unwrap());
        let report = inspect(tmp.path(), &source);
        assert_eq!(report["source_kind"], expected, "{extension}: {report}");
        assert_eq!(report["entries"][0]["kind"], expected, "{extension}");
        assert_eq!(report["entries"][0]["importable"], false);
        assert_eq!(report["entries"][0]["manifest_loadable"], false);
        assert_eq!(report["runtime_compatibility_verified"], false);
        assert!(report["warnings"].to_string().contains("does not execute"));
        let errors = report["errors"].to_string();
        for message in [
            "unsupported input",
            "To proceed: supply one of those supported inputs",
            "v1 directories",
            "paired ASAR",
            "ZPX/ZIP",
            ".atp",
            "not executed",
        ] {
            assert!(errors.contains(message), "{extension}: {errors}");
        }
        if expected == "unsupported_upxs" {
            for message in [
                "v5.0.0",
                "encryption",
                "developer signature",
                "https://res.u-tools.cn/update_description/5.0.0/index.html",
                "no decryption",
            ] {
                assert!(errors.contains(message), "{extension}: {errors}");
            }
        } else {
            assert!(errors.contains("verified format contract"), "{errors}");
            assert!(errors.contains("legally reproducible sample"), "{errors}");
            assert!(!errors.contains("v5.0.0"), "{errors}");
        }
        let target = tmp.path().join(format!("out-{extension}"));
        refused(tmp.path(), &source, &target, expected);
        assert!(!target.exists(), "{extension}: refused input left a target");
        assert_eq!(
            before,
            Sha256::digest(fs::read(&source).unwrap()),
            "{extension}"
        );
        // Remove each spelling before the next on case-insensitive filesystems.
        fs::remove_file(source).unwrap();
    }
    for extension in ["UPX", "UPXS"] {
        fs::write(collection.join(format!("fixture.{extension}")), b"opaque").unwrap();
    }
    let before = hashes(&collection);
    let report = inspect(tmp.path(), &collection);
    assert_eq!(report["source_kind"], "collection");
    let kinds: Vec<_> = report["entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| entry["kind"].as_str().unwrap())
        .collect();
    assert_eq!(kinds, ["unsupported_upx", "unsupported_upxs"]);
    assert_eq!(before, hashes(&collection));
}

#[test]
fn spec_012_r7a_unknown_input_diagnostic_is_format_neutral() {
    let tmp = tempfile::tempdir().unwrap();
    let source = tmp.path().join("unknown.bin");
    fs::write(&source, b"opaque synthetic input").unwrap();
    let before = Sha256::digest(fs::read(&source).unwrap());
    let report = inspect(tmp.path(), &source);
    assert_eq!(report["source_kind"], "unknown");
    assert_eq!(report["entries"][0]["kind"], "unknown");
    assert_eq!(report["entries"][0]["importable"], false);
    let errors = report["errors"].to_string();
    assert!(errors.contains("unsupported input: unknown"), "{errors}");
    assert!(
        errors.contains("To proceed: supply one of those supported inputs"),
        "{errors}"
    );
    assert!(!errors.to_ascii_lowercase().contains("upx"), "{errors}");
    assert!(errors.contains("not executed"), "{errors}");
    let target = tmp.path().join("out");
    refused(tmp.path(), &source, &target, "unsupported input: unknown");
    assert!(!target.exists());
    assert_eq!(before, Sha256::digest(fs::read(source).unwrap()));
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
fn modes(root: &Path) -> BTreeMap<PathBuf, u32> {
    use std::os::unix::fs::PermissionsExt;
    fn visit(root: &Path, path: &Path, out: &mut BTreeMap<PathBuf, u32>) {
        let metadata = fs::symlink_metadata(path).unwrap();
        out.insert(
            path.strip_prefix(root).unwrap().to_path_buf(),
            metadata.permissions().mode() & 0o7777,
        );
        if metadata.is_dir() {
            for item in fs::read_dir(path).unwrap() {
                visit(root, &item.unwrap().path(), out);
            }
        }
    }
    let mut out = BTreeMap::new();
    visit(root, root, &mut out);
    out
}

// Only disposable fixture modes change; restore on panic as well so TempDir can clean up.
#[cfg(unix)]
struct ReadOnlySource {
    root: PathBuf,
    original_modes: BTreeMap<PathBuf, u32>,
}

#[cfg(unix)]
impl ReadOnlySource {
    fn new(root: &Path) -> Self {
        use std::os::unix::fs::PermissionsExt;
        let guard = Self {
            root: root.to_path_buf(),
            original_modes: modes(root),
        };
        for (relative, mode) in &guard.original_modes {
            let path = root.join(relative);
            let metadata = fs::symlink_metadata(&path).unwrap();
            if metadata.file_type().is_symlink() {
                continue;
            }
            let readonly = if metadata.is_dir() || mode & 0o111 != 0 {
                0o555
            } else {
                0o444
            };
            fs::set_permissions(path, fs::Permissions::from_mode(readonly)).unwrap();
        }
        guard
    }
}

#[cfg(unix)]
impl Drop for ReadOnlySource {
    fn drop(&mut self) {
        use std::os::unix::fs::PermissionsExt;
        for (relative, mode) in &self.original_modes {
            let path = self.root.join(relative);
            if fs::symlink_metadata(&path).is_ok_and(|meta| !meta.file_type().is_symlink()) {
                let _ = fs::set_permissions(path, fs::Permissions::from_mode(*mode));
            }
        }
    }
}

#[cfg(unix)]
fn pack(home: &Path, source: &Path, archive: &Path) {
    let out = cli(
        home,
        &[
            "plugin",
            "pack",
            source.to_str().unwrap(),
            "--out",
            archive.to_str().unwrap(),
        ],
    );
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

#[cfg(unix)]
fn assert_non_executing_import(out: &Output) {
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let report: Value = serde_json::from_slice(&out.stdout).unwrap();
    for field in [
        "executed",
        "registered",
        "enabled",
        "permissions_granted",
        "runtime_compatibility_verified",
        "configuration_migrated",
        "user_data_migrated",
    ] {
        assert_eq!(report[field], false, "{field}: {report}");
    }
    assert_eq!(report["requires_rescan"], true);
}

#[cfg(unix)]
fn preload_marker(source: &Path, marker: &Path) {
    fs::write(
        source.join("preload.js"),
        format!(
            "// must never execute\nrequire('fs').writeFileSync({}, 'executed');\n",
            json!(marker.to_str().unwrap())
        ),
    )
    .unwrap();
}

#[cfg(unix)]
#[test]
fn spec_012_r7b_cli_same_source_directory_and_atp_metadata() {
    use std::os::unix::fs::PermissionsExt;
    let tmp = tempfile::tempdir().unwrap();
    let source = fixture(tmp.path(), "same-source", "utools");
    let marker = tmp.path().join("executed.marker");
    preload_marker(&source, &marker);
    fs::create_dir(source.join("assets/empty")).unwrap();
    fs::set_permissions(source.join("preload.js"), fs::Permissions::from_mode(0o755)).unwrap();
    let _readonly = ReadOnlySource::new(&source);
    let before = hashes(&source);
    let before_modes = modes(&source);
    assert_eq!(before_modes[Path::new("preload.js")], 0o555);
    assert_eq!(before_modes[Path::new("index.html")], 0o444);

    let directory_target = tmp.path().join("directory-import");
    assert_non_executing_import(&import(tmp.path(), &source, &directory_target));
    assert_eq!(before, hashes(&source));
    assert_eq!(before_modes, modes(&source));
    assert!(!marker.exists());
    assert_eq!(before, hashes(&directory_target));
    assert!(directory_target.join("assets/empty").is_dir());
    assert_eq!(
        fs::read_dir(directory_target.join("assets/empty"))
            .unwrap()
            .count(),
        0
    );
    let directory_modes = modes(&directory_target);
    for path in before.keys() {
        let expected = if path == Path::new("preload.js") {
            0o755
        } else {
            0o644
        };
        assert_eq!(directory_modes[path], expected, "directory: {path:?}");
    }

    let archive = tmp.path().join("same-source.atp");
    pack(tmp.path(), &source, &archive);
    assert_eq!(before, hashes(&source));
    assert_eq!(before_modes, modes(&source));
    assert!(!marker.exists());
    fs::set_permissions(&archive, fs::Permissions::from_mode(0o444)).unwrap();
    let archive_hash = Sha256::digest(fs::read(&archive).unwrap());
    let archive_mode = fs::metadata(&archive).unwrap().permissions().mode();
    let atp_target = tmp.path().join("atp-import");
    assert_non_executing_import(&import(tmp.path(), &archive, &atp_target));
    assert_eq!(before, hashes(&source));
    assert_eq!(before_modes, modes(&source));
    assert_eq!(archive_hash, Sha256::digest(fs::read(&archive).unwrap()));
    assert_eq!(
        archive_mode,
        fs::metadata(&archive).unwrap().permissions().mode()
    );
    assert!(!marker.exists());
    assert!(!atp_target.join("assets/empty").exists());
    let signature_path = Path::new("ATTOOLS-SIGNATURE.json");
    let mut atp_hashes = hashes(&atp_target);
    assert!(atp_hashes.remove(signature_path).is_some());
    assert_eq!(before, atp_hashes);
    let atp_modes = modes(&atp_target);
    for path in before.keys().map(PathBuf::as_path).chain([signature_path]) {
        assert_eq!(atp_modes[path], 0o644, "ATP: {path:?}");
    }
    let signature: Value =
        serde_json::from_slice(&fs::read(atp_target.join(signature_path)).unwrap()).unwrap();
    assert!(signature["signature"].is_null());
    println!("same-source metadata: {} source files; source preload=0555/ordinary=0444 -> unchanged; directory preload={:04o}/ordinary={:04o}, empty=true, signature=false; ATP preload={:04o}/ordinary={:04o}, empty=false, signature=true; source SHA-256 maps/modes equal after each CLI step; preload marker absent", before.len(), directory_modes[Path::new("preload.js")], directory_modes[Path::new("index.html")], atp_modes[Path::new("preload.js")], atp_modes[Path::new("index.html")]);
    println!(
        "ATP SHA-256 before={archive_hash:x}; after={:x}; mode before/after=0444",
        Sha256::digest(fs::read(&archive).unwrap())
    );
}

#[cfg(unix)]
#[test]
fn spec_012_r7b_cli_same_source_symlink_directory_refusal_and_atp_materialization() {
    use std::os::unix::fs::{symlink, PermissionsExt};
    let tmp = tempfile::tempdir().unwrap();
    let source = fixture(tmp.path(), "same-link-source", "utools");
    let marker = tmp.path().join("executed.marker");
    preload_marker(&source, &marker);
    let link = source.join("main-link.html");
    symlink("index.html", &link).unwrap();
    let link_before = fs::read_link(&link).unwrap();
    let _readonly = ReadOnlySource::new(&source);
    let before = hashes(&source);
    let before_modes = modes(&source);
    let directory_target = tmp.path().join("directory-import");
    refused(tmp.path(), &source, &directory_target, "symbolic link");
    assert!(!directory_target.exists());
    assert_eq!(before, hashes(&source));
    assert_eq!(before_modes, modes(&source));
    assert_eq!(link_before, fs::read_link(&link).unwrap());
    assert!(!marker.exists());

    let archive = tmp.path().join("same-link-source.atp");
    pack(tmp.path(), &source, &archive);
    assert_eq!(before, hashes(&source));
    assert_eq!(before_modes, modes(&source));
    assert_eq!(link_before, fs::read_link(&link).unwrap());
    assert!(!marker.exists());
    fs::set_permissions(&archive, fs::Permissions::from_mode(0o444)).unwrap();
    let archive_hash = Sha256::digest(fs::read(&archive).unwrap());
    let archive_mode = fs::metadata(&archive).unwrap().permissions().mode();
    let atp_target = tmp.path().join("atp-import");
    assert_non_executing_import(&import(tmp.path(), &archive, &atp_target));
    let materialized = atp_target.join("main-link.html");
    let metadata = fs::symlink_metadata(&materialized).unwrap();
    assert!(metadata.is_file());
    assert!(!metadata.file_type().is_symlink());
    assert_eq!(
        fs::read(&materialized).unwrap(),
        fs::read(source.join("index.html")).unwrap()
    );
    let mut atp_hashes = hashes(&atp_target);
    assert!(atp_hashes
        .remove(Path::new("ATTOOLS-SIGNATURE.json"))
        .is_some());
    assert_eq!(before, atp_hashes);
    assert_eq!(before, hashes(&source));
    assert_eq!(before_modes, modes(&source));
    assert!(fs::symlink_metadata(&link)
        .unwrap()
        .file_type()
        .is_symlink());
    assert_eq!(link_before, fs::read_link(&link).unwrap());
    assert_eq!(archive_hash, Sha256::digest(fs::read(&archive).unwrap()));
    assert_eq!(
        archive_mode,
        fs::metadata(&archive).unwrap().permissions().mode()
    );
    assert!(!marker.exists());
    println!("same-source symlink: directory refused, target absent; ATP link=regular file ({:04o}), bytes equal to index.html; original link=index.html unchanged; source SHA-256 maps/modes unchanged after each CLI step; ATP SHA-256/mode unchanged; preload marker absent", metadata.permissions().mode() & 0o7777);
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
