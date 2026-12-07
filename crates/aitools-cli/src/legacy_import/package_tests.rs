use super::*;
use std::io::Cursor;

fn gzip(bytes: &[u8]) -> Vec<u8> {
    let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    encoder.write_all(bytes).unwrap();
    encoder.finish().unwrap()
}
fn brotli(bytes: &[u8]) -> Vec<u8> {
    let mut output = Vec::new();
    {
        let mut encoder = brotli::CompressorWriter::new(&mut output, 4096, 5, 22);
        encoder.write_all(bytes).unwrap();
    }
    output
}
fn fixture(source: &Path, extra: Option<&str>) {
    let manifest = br#"{"name":"fixture","main":"main"}"#;
    if source.extension().unwrap() == "zip" {
        let mut zip = ::zip::ZipWriter::new(Cursor::new(Vec::new()));
        let options = ::zip::write::SimpleFileOptions::default()
            .compression_method(::zip::CompressionMethod::Deflated);
        for (name, bytes) in [("plugin.json", manifest.as_slice()), ("main", b"inert")] {
            zip.start_file(name, options).unwrap();
            zip.write_all(bytes).unwrap();
        }
        if let Some(name) = extra {
            zip.start_file(name, options).unwrap();
        }
        fs::write(source, zip.finish().unwrap().into_inner()).unwrap();
    } else {
        let mut header = serde_json::json!({"files":{
            "plugin.json":{"size":manifest.len(),"offset":"0"},
            "main":{"size":5,"offset":manifest.len().to_string()}
        }});
        if let Some(name) = extra {
            header["files"][name] = serde_json::json!({"size":0,"offset":"0"});
        }
        let header = serde_json::to_vec(&header).unwrap();
        let padded = (header.len() + 3) & !3;
        let mut bytes = Vec::new();
        for n in [4, padded + 8, padded + 4, header.len()] {
            bytes.extend((n as u32).to_le_bytes());
        }
        bytes.extend(header);
        bytes.resize(16 + padded, 0);
        bytes.extend(manifest);
        bytes.extend(b"inert");
        fs::write(source, brotli(&bytes)).unwrap();
    }
}
#[test]
fn spec_012_r7_bounded_decoders_measure_output_and_consumption() {
    let payload = vec![b'x'; 128 * 1024];
    for compressed in [gzip(&payload), brotli(&payload)] {
        assert!(compressed.len() < 2048);
        assert!(compression::zpx(&compressed, 64).is_err());
        assert_eq!(
            compression::zpx(&compressed, payload.len() as u64).unwrap(),
            payload
        );
        for cut in [1, 2, 8] {
            assert!(
                compression::zpx(&compressed[..compressed.len() - cut], payload.len() as u64)
                    .is_err()
            );
        }
        let mut trailing = compressed.clone();
        trailing.extend(b"junk");
        assert!(compression::zpx(&trailing, payload.len() as u64).is_err());
    }
    let mut encoder = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::fast());
    encoder.write_all(&payload).unwrap();
    let compressed = encoder.finish().unwrap();
    assert!(compression::deflate_exact(&compressed, 64).is_err());
    assert!(compression::deflate_exact(&compressed, payload.len() as u64).is_ok());
    assert!(compression::deflate_exact(&compressed, payload.len() as u64 + 1).is_err());
    assert!(
        compression::deflate_exact(&compressed[..compressed.len() - 1], payload.len() as u64)
            .is_err()
    );
    let mut trailing = compressed.clone();
    trailing.extend(&compressed);
    assert!(compression::deflate_exact(&trailing, payload.len() as u64).is_err());
    let mut bad = gzip(&payload);
    let last = bad.len() - 8;
    bad[last] ^= 1;
    assert!(compression::zpx(&bad, payload.len() as u64).is_err());
}
#[test]
fn spec_012_r7_package_budgets_and_aggregate_collection() {
    let tmp = tempfile::tempdir().unwrap();
    for extension in ["zip", "zpx"] {
        let path = tmp.path().join(format!("input.{extension}"));
        fixture(&path, None);
        for limits in [
            LegacyLimits {
                max_entries: 1,
                ..LegacyLimits::default()
            },
            LegacyLimits {
                max_total_bytes: 8,
                ..LegacyLimits::default()
            },
            LegacyLimits {
                max_manifest_bytes: 8,
                ..LegacyLimits::default()
            },
            LegacyLimits {
                max_depth: 0,
                ..LegacyLimits::default()
            },
        ] {
            let report = inspect_with_limits(&path, limits);
            assert!(!report.entries[0].importable, "{report:?}");
        }
        assert!(inspect_with_limits(&path, LegacyLimits::default()).entries[0].importable);
    }
    let report = inspect_with_limits(
        tmp.path(),
        LegacyLimits {
            max_total_bytes: 50,
            ..LegacyLimits::default()
        },
    );
    assert_eq!(report.entries.iter().filter(|e| e.importable).count(), 1);
    assert!(report.errors.join(";").contains("byte limit"));
    let sparse = tmp.path().join("huge.zpx");
    File::create(&sparse)
        .unwrap()
        .set_len(MAX_INPUT + 1)
        .unwrap();
    assert!(inspect_legacy(&sparse)
        .unwrap()
        .errors
        .join(";")
        .contains("compressed input byte limit"));
    assert_eq!(
        MAX_ASAR,
        LegacyLimits::default().max_total_bytes + 8 * 1024 * 1024 + 8
    );
}
#[test]
fn spec_012_r7_package_source_change_rechecked_and_owned_output_cleaned() {
    for extension in ["zip", "zpx"] {
        let tmp = tempfile::tempdir().unwrap();
        let source = tmp.path().join(format!("input.{extension}"));
        fixture(&source, None);
        let (report, plan) = inspect_entry(&source, &mut Budget::new(LegacyLimits::default()));
        assert!(report.importable, "{report:?}");
        let plan = plan.unwrap();
        let before = fs::read(&source).unwrap();
        fs::rename(&source, tmp.path().join("original")).unwrap();
        fs::write(&source, &before).unwrap();
        assert!(recheck_plan(&plan).is_err());
        let out = tmp.path().join("out");
        assert!(copy_to_new_destination(&plan, &out).is_err());
        assert!(!out.exists());
        fs::create_dir(&out).unwrap();
        fs::write(out.join("keep"), b"keep").unwrap();
        assert!(copy_to_new_destination(&plan, &out).is_err());
        assert_eq!(fs::read(out.join("keep")).unwrap(), b"keep");
        assert_eq!(fs::read(&source).unwrap(), before);
    }
}
#[test]
fn spec_012_r7_zip_copy_failure_after_partial_write_cleans_only_owned_target() {
    let tmp = tempfile::tempdir().unwrap();
    let source = tmp.path().join("input.zip");
    fixture(&source, None);
    let (report, plan) = inspect_entry(&source, &mut Budget::new(LegacyLimits::default()));
    assert!(report.importable);
    let mut plan = plan.unwrap();
    plan.package.as_mut().unwrap().members.push(Member {
        relative: PathBuf::from("main"),
        bytes: Some(b"inert".to_vec()),
        executable: false,
    });
    let out = tmp.path().join("out");
    assert!(copy_to_new_destination(&plan, &out).is_err());
    assert!(!out.exists());
    assert!(inspect_legacy(&source).unwrap().entries[0].importable);
}
#[test]
fn spec_012_r7_zip_implicit_parents_count_toward_bounds() {
    let tmp = tempfile::tempdir().unwrap();
    let source = tmp.path().join("input.zip");
    fixture(&source, Some("a/b/c"));
    let report = inspect_with_limits(
        &source,
        LegacyLimits {
            max_entries: 4,
            ..LegacyLimits::default()
        },
    );
    assert!(report.errors.join(";").contains("entry limit"));
    let report = inspect_with_limits(
        &source,
        LegacyLimits {
            max_depth: 2,
            ..LegacyLimits::default()
        },
    );
    assert!(report.errors.join(";").contains("depth limit"));
    let out = tmp.path().join("out");
    import_legacy(&source, &out).unwrap();
    assert!(out.join("a/b/c").is_file());
}
