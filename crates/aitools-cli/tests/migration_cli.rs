//! SPEC-012-R6: explicit, sandbox-only command-line surface.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::process::{Command, Output};

use serde_json::{json, Value};

fn cli(home: &Path, args: &[&str]) -> Output {
    let output = Command::new(env!("CARGO_BIN_EXE_aitools"))
        .args(args)
        .env("HOME", home)
        .env("XDG_CONFIG_HOME", home.join("config"))
        .env("XDG_DATA_HOME", home.join("data"))
        .output()
        .unwrap();
    for stream in [&output.stdout, &output.stderr] {
        assert!(!String::from_utf8_lossy(stream).contains("PRIVATE_FIXTURE_BODY"));
    }
    output
}

fn files(root: &Path) -> BTreeMap<String, Vec<u8>> {
    fn visit(root: &Path, path: &Path, snapshot: &mut BTreeMap<String, Vec<u8>>) {
        for entry in fs::read_dir(path).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                visit(root, &path, snapshot);
            } else {
                let relative = path
                    .strip_prefix(root)
                    .unwrap()
                    .to_str()
                    .unwrap()
                    .to_owned();
                snapshot.insert(relative, fs::read(path).unwrap());
            }
        }
    }
    let mut snapshot = BTreeMap::new();
    visit(root, root, &mut snapshot);
    snapshot
}

fn success(home: &Path, args: &[&str]) -> Value {
    let output = cli(home, args);
    assert!(
        output.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(!String::from_utf8_lossy(&output.stdout).contains("PRIVATE_FIXTURE_BODY"));
    serde_json::from_slice(&output.stdout).unwrap()
}

#[test]
fn spec_012_r6_cli_export_preview_apply_and_rollback_roundtrip() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path();
    let source = home.join("snapshot.json");
    let bundle = home.join("bundle.json");
    let sandbox = home.join("rehearsal");
    let other = home.join("other");
    let original = serde_json::to_vec_pretty(&json!({
        "version": 1,
        "source": "ztools",
        "settings": {"theme": "dark"},
        "plugins": [{
            "source_plugin_id": "demo-notes__dev",
            "target_plugin_id": "demo-notes__dev",
            "data_class": "non_sensitive",
            "documents": [{"id": "welcome", "value": {"body": "PRIVATE_FIXTURE_BODY"}}],
            "attachments": []
        }]
    }))
    .unwrap();
    fs::write(&source, &original).unwrap();
    let source = source.to_str().unwrap();
    let bundle = bundle.to_str().unwrap();
    let sandbox = sandbox.to_str().unwrap();
    let other = other.to_str().unwrap();
    success(home, &["migration", "export", source, "--out", bundle]);
    let initial = success(home, &["migration", "init-sandbox", "--out", sandbox]);
    success(home, &["migration", "init-sandbox", "--out", other]);
    let before = files(Path::new(sandbox));
    let other_before = files(Path::new(other));
    let preview = success(
        home,
        &["migration", "preview", bundle, "--sandbox", sandbox],
    );
    assert_eq!(
        files(Path::new(sandbox)),
        before,
        "preview must be byte-for-byte read-only"
    );
    let fingerprint = preview["fingerprint"]
        .as_str()
        .expect("preview fingerprint");
    let wrong_target = cli(
        home,
        &[
            "migration",
            "apply",
            bundle,
            "--sandbox",
            other,
            "--expect",
            fingerprint,
        ],
    );
    assert!(!wrong_target.status.success());
    assert_eq!(
        files(Path::new(other)),
        other_before,
        "wrong-target refusal must not write"
    );
    let applied = success(
        home,
        &[
            "migration",
            "apply",
            bundle,
            "--sandbox",
            sandbox,
            "--expect",
            fingerprint,
        ],
    );
    let current = applied["current_generation"]
        .as_str()
        .expect("applied generation");
    assert_ne!(applied["current_generation"], initial["current_generation"]);
    let after_apply = files(Path::new(sandbox));
    assert_ne!(
        after_apply.get("CURRENT"),
        before.get("CURRENT"),
        "apply must switch the actual pointer"
    );
    assert!(after_apply
        .iter()
        .any(|(name, bytes)| name.ends_with("state.json")
            && String::from_utf8_lossy(bytes).contains("PRIVATE_FIXTURE_BODY")));
    let stale = cli(
        home,
        &[
            "migration",
            "apply",
            bundle,
            "--sandbox",
            sandbox,
            "--expect",
            fingerprint,
        ],
    );
    assert!(!stale.status.success());
    assert_eq!(
        files(Path::new(sandbox)),
        after_apply,
        "stale-preview refusal must not write"
    );
    let restored = success(
        home,
        &[
            "migration",
            "rollback",
            "--sandbox",
            sandbox,
            "--expect",
            current,
        ],
    );
    assert_eq!(
        restored["current_generation"],
        initial["current_generation"]
    );
    let after_rollback = files(Path::new(sandbox));
    assert_eq!(after_rollback.get("CURRENT"), before.get("CURRENT"));
    for (name, contents) in &before {
        assert_eq!(
            after_rollback.get(name),
            Some(contents),
            "backup changed: {name}"
        );
    }
    for (name, contents) in &after_apply {
        if name != "CURRENT" {
            assert_eq!(
                after_rollback.get(name),
                Some(contents),
                "rollback destroyed retained files: {name}"
            );
        }
    }
    assert_eq!(fs::read(source).unwrap(), original);
    for live_profile in [".aitools", ".ztools", "config", "data"] {
        assert!(!home.join(live_profile).exists());
    }
}

#[cfg(unix)]
#[test]
fn spec_012_r6_cli_rejects_selected_sandbox_symlink_with_dot_suffix() {
    use std::os::unix::fs::symlink;
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path();
    let source = home.join("snapshot.json");
    let bundle = home.join("bundle.json");
    let sandbox = home.join("rehearsal");
    let alias = home.join("alias");
    fs::write(
        &source,
        br#"{"version":1,"source":"aitools","settings":{},"plugins":[]}"#,
    )
    .unwrap();
    success(
        home,
        &[
            "migration",
            "export",
            source.to_str().unwrap(),
            "--out",
            bundle.to_str().unwrap(),
        ],
    );
    success(
        home,
        &[
            "migration",
            "init-sandbox",
            "--out",
            sandbox.to_str().unwrap(),
        ],
    );
    symlink(&sandbox, &alias).unwrap();
    let before = files(&sandbox);
    for selected in [alias.clone(), alias.join(".")] {
        let output = cli(
            home,
            &[
                "migration",
                "preview",
                bundle.to_str().unwrap(),
                "--sandbox",
                selected.to_str().unwrap(),
            ],
        );
        assert!(
            !output.status.success(),
            "selected sandbox symlinks must be refused, including /."
        );
        assert_eq!(files(&sandbox), before);
    }
}

#[test]
fn spec_012_r6_cli_exposes_rehearsal_not_live_profile_migration() {
    let home = tempfile::tempdir().unwrap();
    let output = cli(home.path(), &["migration", "--help"]);
    assert!(output.status.success());
    let help = String::from_utf8(output.stdout).unwrap();
    for subcommand in ["export", "init-sandbox", "preview", "apply", "rollback"] {
        assert!(help.contains(subcommand), "missing command {subcommand}");
    }
    assert!(help.contains("never a live profile"));
    assert_eq!(fs::read_dir(home.path()).unwrap().count(), 0);
}

#[test]
fn spec_012_r6_cli_requires_explicit_paths_and_expectations() {
    let home = tempfile::tempdir().unwrap();
    for args in [
        vec!["migration", "export", "snapshot.json"],
        vec!["migration", "init-sandbox"],
        vec!["migration", "preview", "bundle.json"],
        vec!["migration", "apply", "bundle.json", "--sandbox", "sandbox"],
        vec!["migration", "rollback", "--sandbox", "sandbox"],
    ] {
        let output = cli(home.path(), &args);
        assert!(!output.status.success(), "unexpected success: {args:?}");
        let error = String::from_utf8(output.stderr).unwrap();
        assert!(error.contains("required"), "{error}");
    }
    assert_eq!(fs::read_dir(home.path()).unwrap().count(), 0);
}
