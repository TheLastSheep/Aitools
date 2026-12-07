//! SPEC-012-R5a: synthetic ASARs only; no plugin code is executed.
use aitools_cli::legacy_import::{import_legacy, inspect_legacy};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{fs, path::Path};

fn write_raw(path: &Path, header: &[u8], payload: &[u8]) {
    let aligned = (header.len() + 3) & !3;
    let mut bytes = Vec::new();
    bytes.extend(4u32.to_le_bytes());
    bytes.extend(((aligned + 8) as u32).to_le_bytes());
    bytes.extend(((aligned + 4) as u32).to_le_bytes());
    bytes.extend((header.len() as u32).to_le_bytes());
    bytes.extend(header);
    bytes.resize(16 + aligned, 0);
    bytes.extend(payload);
    fs::write(path, bytes).unwrap();
}
fn write(path: &Path, header: &Value, payload: &[u8]) {
    write_raw(path, &serde_json::to_vec(header).unwrap(), payload);
}
fn integrity(bytes: &[u8]) -> Value {
    json!({"algorithm":"SHA256", "hash":format!("{:x}", Sha256::digest(bytes)),
        "blockSize":4, "blocks":bytes.chunks(4).map(|b| format!("{:x}",Sha256::digest(b))).collect::<Vec<_>>()})
}
fn fixture(path: &Path, unpack_main: bool) -> Value {
    let manifest = br#"{"name":"archive-fixture","main":"index.html","preload":"preload.js","logo":"assets/logo.svg","features":[{"code":"original","cmds":["fixture"]}]}"#;
    let mut payload = manifest.to_vec();
    let mut header = json!({"files": {
        "plugin.json":{"offset":"0","size":manifest.len(),"integrity":integrity(manifest)},
        "index.html":{"offset":manifest.len().to_string(),"size":4,"integrity":integrity(b"main")},
        "preload.js":{"unpacked":true,"size":7,"integrity":integrity(b"// inert")},
        "assets":{"files": {"logo.svg":{"unpacked":true,"size":6},"native.node":{"unpacked":true,"size":6}}},
        "run":{"offset":(manifest.len()+4).to_string(),"size":3,"executable":true}
    }});
    // Fix exact inert preload size; no script is run by these tests.
    header["files"]["preload.js"]["size"] = json!(8);
    payload.extend(b"mainrun");
    if unpack_main {
        header["files"]["index.html"]
            .as_object_mut()
            .unwrap()
            .remove("offset");
        header["files"]["index.html"]["unpacked"] = json!(true);
    }
    let sidecar = path.with_file_name(format!(
        "{}.unpacked",
        path.file_name().unwrap().to_str().unwrap()
    ));
    fs::create_dir_all(sidecar.join("assets")).unwrap();
    fs::write(sidecar.join("preload.js"), b"// inert").unwrap();
    fs::write(sidecar.join("assets/logo.svg"), b"<svg/>").unwrap();
    fs::write(sidecar.join("assets/native.node"), b"native").unwrap();
    if unpack_main {
        fs::write(sidecar.join("index.html"), b"main").unwrap();
    }
    write(path, &header, &payload);
    header
}
fn rejected(path: &Path, expected: &str) {
    let report = inspect_legacy(path).unwrap();
    assert!(!report.entries[0].importable, "{report:?}");
    assert!(report.errors.join(";").contains(expected), "{report:?}");
    let out = path.with_extension("output");
    assert!(import_legacy(path, &out).is_err());
    assert!(!out.exists());
}
// Complete archive bytes produced independently by @electron/asar 4.1.0
// createPackageWithOptions({unpack:'{preload.js,*.node}'}), not write_raw().
const OFFICIAL_ASAR_BASE64: &str = "BAAAAOwGAADoBgAA4QYAAHsiZmlsZXMiOnsiYXNzZXRzIjp7ImZpbGVzIjp7ImxvZ28uc3ZnIjp7InNpemUiOjYsIm9mZnNldCI6IjAiLCJpbnRlZ3JpdHkiOnsiYWxnb3JpdGhtIjoiU0hBMjU2IiwiaGFzaCI6ImQ0ZGM1NjY2OTE0MzAzNGYzMWFhMzA5NjM1ZDQxMTNkOWFkNzZhMDJiMTczOWRhMjJjOTY1ZWQyMDQ5YmU5ZTYiLCJibG9ja1NpemUiOjQxOTQzMDQsImJsb2NrcyI6WyJkNGRjNTY2NjkxNDMwMzRmMzFhYTMwOTYzNWQ0MTEzZDlhZDc2YTAyYjE3MzlkYTIyYzk2NWVkMjA0OWJlOWU2Il19fSwibmF0aXZlLm5vZGUiOnsic2l6ZSI6MjAsInVucGFja2VkIjp0cnVlLCJpbnRlZ3JpdHkiOnsiYWxnb3JpdGhtIjoiU0hBMjU2IiwiaGFzaCI6IjIxMjQ0MmYwNDc5NTIzNDRlMGZlZTRhYjJmOTEwZjRkM2RmMjUwNThiYWY4MGQxODk4MmI0YWJlOTNlYTY3ZTIiLCJibG9ja1NpemUiOjQxOTQzMDQsImJsb2NrcyI6WyIyMTI0NDJmMDQ3OTUyMzQ0ZTBmZWU0YWIyZjkxMGY0ZDNkZjI1MDU4YmFmODBkMTg5ODJiNGFiZTkzZWE2N2UyIl19fX19LCJlbXB0eSI6eyJzaXplIjowLCJvZmZzZXQiOiI2IiwiaW50ZWdyaXR5Ijp7ImFsZ29yaXRobSI6IlNIQTI1NiIsImhhc2giOiJlM2IwYzQ0Mjk4ZmMxYzE0OWFmYmY0Yzg5OTZmYjkyNDI3YWU0MWU0NjQ5YjkzNGNhNDk1OTkxYjc4NTJiODU1IiwiYmxvY2tTaXplIjo0MTk0MzA0LCJibG9ja3MiOlsiZTNiMGM0NDI5OGZjMWMxNDlhZmJmNGM4OTk2ZmI5MjQyN2FlNDFlNDY0OWI5MzRjYTQ5NTk5MWI3ODUyYjg1NSJdfX0sImluZGV4Lmh0bWwiOnsic2l6ZSI6MjEsIm9mZnNldCI6IjYiLCJpbnRlZ3JpdHkiOnsiYWxnb3JpdGhtIjoiU0hBMjU2IiwiaGFzaCI6IjFlN2RiMTdkNTQ3NWNhYzIyOTkxNWM3N2Y0OTYxOTI1M2RkYzQxYzk0NDFkZDFjZmNiYzQzOTNhNjVhNjY2NWMiLCJibG9ja1NpemUiOjQxOTQzMDQsImJsb2NrcyI6WyIxZTdkYjE3ZDU0NzVjYWMyMjk5MTVjNzdmNDk2MTkyNTNkZGM0MWM5NDQxZGQxY2ZjYmM0MzkzYTY1YTY2NjVjIl19fSwicGx1Z2luLmpzb24iOnsic2l6ZSI6MTYwLCJvZmZzZXQiOiIyNyIsImludGVncml0eSI6eyJhbGdvcml0aG0iOiJTSEEyNTYiLCJoYXNoIjoiOGYxYTViOGZlZmE3Y2Y3YmRjMTk2MGY0ZTcxNTVkNDQ5MzNlZmU5YjU3MjlhZTRhMGM5NWMxNjgwZjVlMTE5NCIsImJsb2NrU2l6ZSI6NDE5NDMwNCwiYmxvY2tzIjpbIjhmMWE1YjhmZWZhN2NmN2JkYzE5NjBmNGU3MTU1ZDQ0OTMzZWZlOWI1NzI5YWU0YTBjOTVjMTY4MGY1ZTExOTQiXX19LCJwcmVsb2FkLmpzIjp7InNpemUiOjIzLCJ1bnBhY2tlZCI6dHJ1ZSwiaW50ZWdyaXR5Ijp7ImFsZ29yaXRobSI6IlNIQTI1NiIsImhhc2giOiJmYTFlODBiYjhlZjAwZTJjMGY1NDZjNzZhY2FhMGQxODdjNzQ2NzdiNzc5NGEyNWI5OTA3MzZlNjkzZjVmY2Q4IiwiYmxvY2tTaXplIjo0MTk0MzA0LCJibG9ja3MiOlsiZmExZTgwYmI4ZWYwMGUyYzBmNTQ2Yzc2YWNhYTBkMTg3Yzc0Njc3Yjc3OTRhMjViOTkwNzM2ZTY5M2Y1ZmNkOCJdfX0sInJ1biI6eyJzaXplIjoyMywib2Zmc2V0IjoiMTg3IiwiaW50ZWdyaXR5Ijp7ImFsZ29yaXRobSI6IlNIQTI1NiIsImhhc2giOiIwZmRiOGI2MmNhYjMwODJlOGVjYmJkMjBmOTVlNTQ2NDljMDFkYTdjNDQ4ZmRiZDJmMTllOTg4MTc1N2RkMjQ1IiwiYmxvY2tTaXplIjo0MTk0MzA0LCJibG9ja3MiOlsiMGZkYjhiNjJjYWIzMDgyZThlY2JiZDIwZjk1ZTU0NjQ5YzAxZGE3YzQ0OGZkYmQyZjE5ZTk4ODE3NTdkZDI0NSJdfSwiZXhlY3V0YWJsZSI6dHJ1ZX19fQAAADxzdmcvPjxwPnN5bnRoZXRpYyBvbmx5PC9wPnsibmFtZSI6Im9mZmljaWFsLXN5bnRoZXRpYyIsIm1haW4iOiJpbmRleC5odG1sIiwicHJlbG9hZCI6InByZWxvYWQuanMiLCJsb2dvIjoiYXNzZXRzL2xvZ28uc3ZnIiwiZmVhdHVyZXMiOlt7ImNvZGUiOiJ1bmNoYW5nZWQuY29tbWFuZCIsImNtZHMiOlsic3ludGhldGljIl19XX1pbmVydCBleGVjdXRhYmxlIGludGVudA==";

#[test]
fn spec_012_r5a_official_asar_4_1_0_independent_fixture() {
    use base64::Engine;
    let tmp = tempfile::tempdir().unwrap();
    let source = tmp.path().join("official.asar");
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(OFFICIAL_ASAR_BASE64)
        .unwrap();
    fs::write(&source, &bytes).unwrap();
    let sidecar = tmp.path().join("official.asar.unpacked");
    fs::create_dir_all(sidecar.join("assets")).unwrap();
    fs::write(sidecar.join("preload.js"), b"// inert; never execute").unwrap();
    fs::write(sidecar.join("assets/native.node"), b"inert native fixture").unwrap();
    let report = inspect_legacy(&source).unwrap();
    assert!(report.entries[0].importable, "{report:?}");
    let out = tmp.path().join("out");
    import_legacy(&source, &out).unwrap();
    for (name, content) in [
        ("index.html", "<p>synthetic only</p>"),
        ("preload.js", "// inert; never execute"),
        ("assets/logo.svg", "<svg/>"),
        ("assets/native.node", "inert native fixture"),
        ("run", "inert executable intent"),
        ("empty", ""),
    ] {
        assert_eq!(fs::read(out.join(name)).unwrap(), content.as_bytes());
    }
    assert_eq!(fs::read(&source).unwrap(), bytes);
    assert_eq!(
        aitools_core::load_plugin_dir(&out)
            .unwrap()
            .v1
            .unwrap()
            .features[0]
            .code,
        "unchanged.command"
    );
}

#[test]
fn spec_012_r5a_packed_and_unpacked_import_preserves_content_and_review_boundaries() {
    for unpack_main in [false, true] {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("fixture.asar");
        fixture(&path, unpack_main);
        let before = fs::read(&path).unwrap();
        let report = inspect_legacy(&path).unwrap();
        assert!(report.entries[0].importable, "{report:?}");
        assert!(report.entries[0].manifest_loadable);
        assert!(!report.runtime_compatibility_verified);
        let risks = report.entries[0].risks.join(";");
        assert!(
            risks.contains("native") && risks.contains("preload") && risks.contains("integrity")
        );
        let target = tmp.path().join("out");
        import_legacy(&path, &target).unwrap();
        for (name, bytes) in [
            ("index.html", b"main".as_slice()),
            ("preload.js", b"// inert"),
            ("assets/logo.svg", b"<svg/>"),
            ("assets/native.node", b"native"),
            ("run", b"run"),
        ] {
            assert_eq!(fs::read(target.join(name)).unwrap(), bytes);
        }
        assert_eq!(fs::read(&path).unwrap(), before);
        assert_eq!(
            aitools_core::load_plugin_dir(&target)
                .unwrap()
                .v1
                .unwrap()
                .features[0]
                .code,
            "original"
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::metadata(target.join("run"))
                    .unwrap()
                    .permissions()
                    .mode()
                    & 0o7111,
                0o111
            );
        }
        fs::write(target.join("sentinel"), b"keep").unwrap();
        assert!(import_legacy(&path, &target).is_err());
        assert_eq!(fs::read(target.join("sentinel")).unwrap(), b"keep");
    }
}
#[test]
fn spec_012_r5a_pair_resolution_collection_dedup_orphan_and_overlap() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("fixture.asar");
    fixture(&path, false);
    let sidecar = tmp.path().join("fixture.asar.unpacked");
    assert!(inspect_legacy(&sidecar).unwrap().entries[0].importable);
    let report = inspect_legacy(tmp.path()).unwrap();
    assert_eq!(report.entries.len(), 1, "{report:?}");
    assert!(import_legacy(&path, &sidecar.join("out")).is_err());
    assert!(!sidecar.join("out").exists());
    import_legacy(&sidecar, &tmp.path().join("out")).unwrap();
    let orphan = tmp.path().join("orphan.asar.unpacked");
    fs::create_dir(&orphan).unwrap();
    rejected(&orphan, "orphan");
}
#[test]
fn spec_012_r5a_sidecar_missing_size_integrity_blocks_and_extras_fail_closed() {
    for case in ["missing", "size", "hash", "blocks", "extra"] {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("fixture.asar");
        fixture(&path, false);
        let sidecar = tmp.path().join("fixture.asar.unpacked");
        let expected = match case {
            "missing" => {
                fs::remove_file(sidecar.join("preload.js")).unwrap();
                "sidecar"
            }
            "size" => {
                fs::write(sidecar.join("preload.js"), b"short").unwrap();
                "size"
            }
            "hash" => {
                fs::write(sidecar.join("preload.js"), b"bad hash").unwrap();
                "integrity"
            }
            "blocks" => {
                let bytes = fs::read(&path).unwrap();
                let len = u32::from_le_bytes(bytes[12..16].try_into().unwrap()) as usize;
                let mut header: Value = serde_json::from_slice(&bytes[16..16 + len]).unwrap();
                header["files"]["preload.js"]["integrity"]["blocks"][0] = json!("0".repeat(64));
                let start = 8 + u32::from_le_bytes(bytes[4..8].try_into().unwrap()) as usize;
                write(&path, &header, &bytes[start..]);
                "integrity"
            }
            _ => {
                fs::write(sidecar.join("extra"), b"not declared").unwrap();
                "undeclared"
            }
        };
        rejected(&path, expected);
    }
}
#[test]
fn spec_012_r5a_malicious_headers_paths_links_overflow_and_duplicate_keys() {
    let cases = [
        (r#"{"files":{},"files":{}}"#, "duplicate"),
        (
            r#"{"files":{"x":{"size":0,"size":1,"offset":"0"}}}"#,
            "duplicate",
        ),
        (r#"{"files":{"../x":{"size":0,"offset":"0"}}}"#, "path"),
        (r#"{"files":{"/x":{"size":0,"offset":"0"}}}"#, "path"),
        (r#"{"files":{"C:x":{"size":0,"offset":"0"}}}"#, "path"),
        (r#"{"files":{"x\\y":{"size":0,"offset":"0"}}}"#, "path"),
        (r#"{"files":{"x\u0000":{"size":0,"offset":"0"}}}"#, "path"),
        (
            r#"{"files":{"X":{"size":0,"offset":"0"},"x":{"size":0,"offset":"0"}}}"#,
            "collid",
        ),
        (
            r#"{"files":{"é":{"size":0,"offset":"0"},"é":{"size":0,"offset":"0"}}}"#,
            "path",
        ),
        (r#"{"files":{"x.":{"size":0,"offset":"0"}}}"#, "path"),
        (r#"{"files":{"x":{"link":"plugin.json"}}}"#, "link"),
        (
            r#"{"files":{"x":{"size":1,"offset":"18446744073709551615"}}}"#,
            "range",
        ),
        (
            r#"{"files":{"x":{"size":1,"offset":"18446744073709551616"}}}"#,
            "offset",
        ),
        (r#"{"files":{"x":{"size":-1,"offset":"0"}}}"#, "integer"),
        (
            r#"{"files":{"x":{"size":0,"offset":null,"offset":"0"}}}"#,
            "duplicate",
        ),
        (
            r#"{"files":{"x":{"size":0,"offset":"0","integrity":{"algorithm":"SHA256","hash":"x","hash":"y","blockSize":4,"blocks":[]}}}}"#,
            "duplicate",
        ),
        (r#"{"files":{"x":{"size":20,"offset":"0"}}}"#, "range"),
    ];
    for (header, message) in cases {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("malicious.asar");
        write_raw(&path, header.as_bytes(), &[]);
        rejected(&path, message);
    }
}
#[test]
fn spec_012_r5a_packed_preload_native_and_unpacked_manifest() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("mixed.asar");
    let mut header = fixture(&path, false);
    let before = fs::read(&path).unwrap();
    let start = 8 + u32::from_le_bytes(before[4..8].try_into().unwrap()) as usize;
    let mut payload = before[start..].to_vec();
    let sidecar = tmp.path().join("mixed.asar.unpacked");
    let preload = &mut header["files"]["preload.js"];
    preload.as_object_mut().unwrap().remove("unpacked");
    preload["offset"] = json!(payload.len().to_string());
    payload.extend(fs::read(sidecar.join("preload.js")).unwrap());
    fs::remove_file(sidecar.join("preload.js")).unwrap();
    let native = &mut header["files"]["assets"]["files"]["native.node"];
    native.as_object_mut().unwrap().remove("unpacked");
    native["offset"] = json!(payload.len().to_string());
    payload.extend(b"native");
    fs::remove_file(sidecar.join("assets/native.node")).unwrap();
    let manifest = &mut header["files"]["plugin.json"];
    fs::write(
        sidecar.join("plugin.json"),
        &payload[..manifest["size"].as_u64().unwrap() as usize],
    )
    .unwrap();
    manifest.as_object_mut().unwrap().remove("offset");
    manifest["unpacked"] = json!(true);
    write(&path, &header, &payload);
    let report = inspect_legacy(&path).unwrap();
    assert!(report.entries[0].importable, "{report:?}");
    let output = tmp.path().join("out");
    import_legacy(&path, &output).unwrap();
    assert_eq!(fs::read(output.join("preload.js")).unwrap(), b"// inert");
    assert_eq!(
        fs::read(output.join("assets/native.node")).unwrap(),
        b"native"
    );
    assert_eq!(
        fs::read(output.join("plugin.json")).unwrap(),
        fs::read(sidecar.join("plugin.json")).unwrap()
    );
}

#[test]
fn spec_012_r5a_malformed_integrity_and_nonzero_pickle_padding() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("integrity.asar");
    let bytes = br#"{"name":"x","main":"plugin.json"}"#;
    for (key, value) in [
        ("algorithm", json!("SHA1")),
        ("blockSize", json!(0)),
        ("blocks", json!([])),
        ("hash", json!("not-hex")),
        ("blocks", json!(["bad"])),
    ] {
        let mut i = integrity(bytes);
        i[key] = value;
        write(
            &path,
            &json!({"files":{"plugin.json":{"size":bytes.len(),"offset":"0","integrity":i}}}),
            bytes,
        );
        rejected(&path, "integrity");
    }
    write_raw(&path, b"{\"files\":{}} ", &[]);
    let mut malformed = fs::read(&path).unwrap();
    *malformed.last_mut().unwrap() = 1;
    fs::write(&path, malformed).unwrap();
    rejected(&path, "padding");
}

#[test]
fn spec_012_r5a_pickle_bounds_truncation_and_shared_packed_ranges() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("test.asar");
    for bytes in [vec![], vec![4, 0, 0, 0, 255, 255, 255, 255], vec![0; 16]] {
        fs::write(&path, bytes).unwrap();
        rejected(&path, "ASAR");
    }
    let manifest = br#"{"name":"shared","main":"main"}"#;
    let header = json!({"files":{
        "plugin.json":{"size":manifest.len(),"offset":"0"},
        "main":{"size":manifest.len(),"offset":"0"},
        "same":{"size":manifest.len(),"offset":"0"}
    }});
    write(&path, &header, manifest);
    assert!(inspect_legacy(&path).unwrap().entries[0].importable);
    let target = tmp.path().join("out");
    import_legacy(&path, &target).unwrap();
    assert_eq!(fs::read(target.join("same")).unwrap(), manifest);
    let mut bytes = fs::read(&path).unwrap();
    bytes.pop();
    fs::write(&path, bytes).unwrap();
    rejected(&path, "range");
}
#[test]
fn spec_012_r5a_bounds_manifest_total_entries_depth_and_pickle_structure() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("bounds.asar");
    write(
        &path,
        &json!({"files":{"large":{"size":256*1024*1024+1_u64,"offset":"0"}}}),
        &[],
    );
    rejected(&path, "byte limit");
    let big = vec![b' '; 1024 * 1024 + 1];
    write(
        &path,
        &json!({"files":{"plugin.json":{"size":big.len(),"offset":"0"}}}),
        &big,
    );
    rejected(&path, "manifest byte limit");
    let mut tree = json!({"size":0,"offset":"0"});
    for _ in 0..33 {
        tree = json!({"files":{"d":tree}});
    }
    write(&path, &tree, &[]);
    rejected(&path, "depth limit");
    let files: serde_json::Map<String, Value> = (0..10_001)
        .map(|i| (format!("f{i}"), json!({"size":0,"offset":"0"})))
        .collect();
    write(&path, &json!({"files":files}), &[]);
    rejected(&path, "entry limit");
    for (index, value) in [(0, 8), (4, 9), (8, 0), (12, 255)] {
        write(&path, &json!({"files":{}}), &[]);
        let mut bytes = fs::read(&path).unwrap();
        bytes[index] = value;
        fs::write(&path, bytes).unwrap();
        rejected(&path, "ASAR");
    }
}

#[test]
fn spec_012_r5a_packed_integrity_dual_manifests_and_active_entrypoints() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("packed.asar");
    for (manifest, extra, expected) in [
        (json!({"name":"x","main":"../escape"}), false, "entrypoint"),
        (
            json!({"name":"x","development":{"main":"http://localhost:1234"}}),
            false,
            "entrypoint",
        ),
        (json!({"name":"x","main":"missing"}), false, "entrypoint"),
        (json!({"name":"x","main":"plugin.json"}), true, "ambiguous"),
    ] {
        let bytes = serde_json::to_vec(&manifest).unwrap();
        let mut header = json!({"files":{"plugin.json":{"size":bytes.len(),"offset":"0"}}});
        if extra {
            header["files"]["aitools.manifest.json"] = json!({"size":0,"offset":"0"});
        }
        write(&path, &header, &bytes);
        rejected(&path, expected);
    }
    let bytes =
        br#"{"name":"x","main":"plugin.json","development":{"main":"https://inactive.invalid"}}"#;
    let mut header = json!({"files":{"plugin.json":{"size":bytes.len(),"offset":"0","integrity":integrity(bytes)}}});
    write(&path, &header, bytes);
    assert!(inspect_legacy(&path).unwrap().entries[0].importable);
    header["files"]["plugin.json"]["integrity"]["hash"] = json!("0".repeat(64));
    write(&path, &header, bytes);
    rejected(&path, "integrity file hash");
}

#[test]
fn spec_012_r5a_rejects_case_aliases_of_reserved_v2_manifest() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("dual.asar");
    let manifest = br#"{"name":"v1","main":"index.html"}"#;
    let mut payload = manifest.to_vec();
    payload.extend(b"inert{}");
    for reserved in [
        "aitools.manifest.json",
        "AITOOLS.MANIFEST.JSON",
        "Aitools.Manifest.Json",
    ] {
        let mut header = json!({"files":{
            "plugin.json":{"size":manifest.len(),"offset":"0"},
            "index.html":{"size":5,"offset":manifest.len().to_string()}
        }});
        header["files"][reserved] = json!({"size":2,"offset":(manifest.len()+5).to_string()});
        write(&path, &header, &payload);
        let before = fs::read(&path).unwrap();
        rejected(&path, "ambiguous");
        assert_eq!(fs::read(&path).unwrap(), before);
    }
}

#[cfg(unix)]
#[test]
fn spec_012_r5a_read_only_sources_and_sidecar_executable_bits() {
    use std::os::unix::fs::PermissionsExt;
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("readonly.asar");
    fixture(&path, false);
    let sidecar = tmp.path().join("readonly.asar.unpacked");
    fs::set_permissions(&path, fs::Permissions::from_mode(0o444)).unwrap();
    fs::set_permissions(
        sidecar.join("preload.js"),
        fs::Permissions::from_mode(0o4555),
    )
    .unwrap();
    fs::set_permissions(&sidecar, fs::Permissions::from_mode(0o555)).unwrap();
    let before = fs::read(&path).unwrap();
    let target = tmp.path().join("out");
    import_legacy(&path, &target).unwrap();
    assert_eq!(fs::read(&path).unwrap(), before);
    assert_eq!(
        fs::metadata(target.join("preload.js"))
            .unwrap()
            .permissions()
            .mode()
            & 0o7777,
        0o755
    );
    assert_eq!(
        fs::metadata(&path).unwrap().permissions().mode() & 0o777,
        0o444
    );
    fs::set_permissions(&sidecar, fs::Permissions::from_mode(0o755)).unwrap();
}

#[cfg(unix)]
#[test]
fn spec_012_r5a_sidecar_symlink_roots_parents_and_special_files() {
    use std::os::unix::{fs::symlink, net::UnixListener};
    for case in ["root", "parent", "file", "special"] {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("test.asar");
        fixture(&path, false);
        let sidecar = tmp.path().join("test.asar.unpacked");
        let mut socket = None;
        match case {
            "root" => {
                fs::rename(&sidecar, tmp.path().join("real")).unwrap();
                symlink(tmp.path().join("real"), &sidecar).unwrap();
            }
            "parent" => {
                fs::rename(sidecar.join("assets"), tmp.path().join("assets")).unwrap();
                symlink(tmp.path().join("assets"), sidecar.join("assets")).unwrap();
            }
            "file" => {
                fs::remove_file(sidecar.join("preload.js")).unwrap();
                symlink("assets/logo.svg", sidecar.join("preload.js")).unwrap();
            }
            _ => {
                fs::remove_file(sidecar.join("preload.js")).unwrap();
                socket = Some(UnixListener::bind(sidecar.join("preload.js")).unwrap());
            }
        }
        rejected(
            &path,
            if case == "special" {
                "special"
            } else {
                "symbolic link"
            },
        );
        drop(socket);
    }
}
