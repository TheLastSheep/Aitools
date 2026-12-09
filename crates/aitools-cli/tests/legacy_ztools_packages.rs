//! SPEC-012-R7: inert, self-contained package fixtures; never execute plugin code.
use aitools_cli::legacy_import::{import_legacy, inspect_legacy};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{fs, io::Write};

const MANIFEST: &[u8] = br#"{"name":"ztools-fixture","main":"index.html","preload":"preload.js","unpack":"*.node","features":[{"code":"unchanged","cmds":["fixture"]}]}"#;
fn files() -> Vec<(&'static str, &'static [u8], u32)> {
    vec![
        ("plugin.json", MANIFEST, 0o100644),
        ("index.html", b"inert html", 0o100644),
        ("preload.js", b"// never execute", 0o100755),
        ("native/", b"", 0o40755),
        ("native/addon.node", b"inert native", 0o100644),
        ("empty/", b"", 0o40755),
    ]
}
fn asar(header: &Value, payload: &[u8]) -> Vec<u8> {
    let header = serde_json::to_vec(header).unwrap();
    let aligned = (header.len() + 3) & !3;
    let mut bytes = Vec::new();
    bytes.extend(4u32.to_le_bytes());
    bytes.extend(((aligned + 8) as u32).to_le_bytes());
    bytes.extend(((aligned + 4) as u32).to_le_bytes());
    bytes.extend((header.len() as u32).to_le_bytes());
    bytes.extend(header);
    bytes.resize(16 + aligned, 0);
    bytes.extend(payload);
    bytes
}
fn basic_asar() -> Vec<u8> {
    let mut bytes = MANIFEST.to_vec();
    bytes.extend(b"inert html// never execute");
    asar(
        &json!({"files":{
            "plugin.json":{"offset":"0","size":MANIFEST.len()},
            "index.html":{"offset":MANIFEST.len().to_string(),"size":10},
            "preload.js":{"offset":(MANIFEST.len()+10).to_string(),"size":16,"executable":true}
        }}),
        &bytes,
    )
}
fn compress(bytes: &[u8], gzip: bool) -> Vec<u8> {
    let mut out = Vec::new();
    if gzip {
        let mut encoder = flate2::write::GzEncoder::new(&mut out, flate2::Compression::fast());
        encoder.write_all(bytes).unwrap();
        encoder.finish().unwrap();
    } else {
        let mut encoder = brotli::CompressorWriter::new(&mut out, 4096, 5, 22);
        encoder.write_all(bytes).unwrap();
    }
    out
}
// Independent ZIP framing (not ZipWriter) permits deliberate duplicate central names.
fn crc(bytes: &[u8]) -> u32 {
    let mut crc = !0u32;
    for b in bytes {
        crc ^= *b as u32;
        for _ in 0..8 {
            crc = (crc >> 1) ^ (0xedb88320 & 0u32.wrapping_sub(crc & 1));
        }
    }
    !crc
}
fn u16le(out: &mut Vec<u8>, n: u16) {
    out.extend(n.to_le_bytes());
}
fn u32le(out: &mut Vec<u8>, n: u32) {
    out.extend(n.to_le_bytes());
}
fn zip(items: &[(&str, &[u8], u32)], deflate: bool, descriptor: bool) -> Vec<u8> {
    zip_payloads(items, deflate, descriptor, |_| {})
}
fn zip_payloads(
    items: &[(&str, &[u8], u32)],
    deflate: bool,
    descriptor: bool,
    mutate: impl Fn(&mut Vec<u8>),
) -> Vec<u8> {
    zip_metadata(items, deflate, descriptor, &[], None, mutate)
}
fn zip_metadata(
    items: &[(&str, &[u8], u32)],
    deflate: bool,
    descriptor: bool,
    extra: &[u8],
    attributes: Option<u32>,
    mutate: impl Fn(&mut Vec<u8>),
) -> Vec<u8> {
    let mut out = Vec::new();
    let mut central = Vec::new();
    for (name, bytes, mode) in items {
        let mut data = Vec::new();
        if deflate {
            let mut encoder =
                flate2::write::DeflateEncoder::new(&mut data, flate2::Compression::fast());
            encoder.write_all(bytes).unwrap();
            encoder.finish().unwrap();
        } else {
            data.extend(*bytes);
        }
        mutate(&mut data);
        let offset = out.len() as u32;
        u32le(&mut out, 0x04034b50);
        u16le(&mut out, 20);
        u16le(&mut out, if descriptor { 8 } else { 0 });
        u16le(&mut out, if deflate { 8 } else { 0 });
        u32le(&mut out, 0);
        for value in [crc(bytes), data.len() as u32, bytes.len() as u32] {
            u32le(&mut out, if descriptor { 0 } else { value });
        }
        u16le(&mut out, name.len() as u16);
        u16le(&mut out, extra.len() as u16);
        out.extend(name.as_bytes());
        out.extend(extra);
        out.extend(&data);
        if descriptor {
            u32le(&mut out, 0x08074b50);
            for value in [crc(bytes), data.len() as u32, bytes.len() as u32] {
                u32le(&mut out, value);
            }
        }
        u32le(&mut central, 0x02014b50);
        u16le(&mut central, 0x0314);
        u16le(&mut central, 20);
        u16le(&mut central, if descriptor { 8 } else { 0 });
        u16le(&mut central, if deflate { 8 } else { 0 });
        u32le(&mut central, 0);
        u32le(&mut central, crc(bytes));
        u32le(&mut central, data.len() as u32);
        u32le(&mut central, bytes.len() as u32);
        u16le(&mut central, name.len() as u16);
        u16le(&mut central, extra.len() as u16);
        for _ in 0..3 {
            u16le(&mut central, 0);
        }
        u32le(&mut central, attributes.unwrap_or(mode << 16));
        u32le(&mut central, offset);
        central.extend(name.as_bytes());
        central.extend(extra);
    }
    let start = out.len() as u32;
    let size = central.len() as u32;
    out.extend(central);
    u32le(&mut out, 0x06054b50);
    u32le(&mut out, 0);
    u16le(&mut out, items.len() as u16);
    u16le(&mut out, items.len() as u16);
    u32le(&mut out, size);
    u32le(&mut out, start);
    u16le(&mut out, 0);
    out
}
fn rejected(bytes: &[u8], ext: &str) {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join(format!("bad.{ext}"));
    fs::write(&path, bytes).unwrap();
    let report = inspect_legacy(&path).unwrap();
    assert!(!report.entries[0].importable, "{report:?}");
    assert!(!report.errors.is_empty());
    assert!(import_legacy(&path, &tmp.path().join("out")).is_err());
    assert!(!tmp.path().join("out").exists());
    assert_eq!(fs::read(path).unwrap(), bytes);
}
// Independent static output: ZTools 9b15fb1 zpxArchive.ts:242-259 algorithm,
// @electron/asar 4.1.0 createPackage + node:zlib Brotli quality 5 / gzip.
// Generated from inert files only (including .node and manifest.unpack), no plugin execution.
// ASAR SHA256: 17f36eec30a91f50a523a3f4757898c992bcd6955b36475e3378d47a3fb5ee79.
const OFFICIAL_BROTLI: &str = "G/QGAGTTVoaoKW5UZvbvbFkGbbhL/2VQYD/j/s+5eGYTHNCMK6mCgqP8j3bVdH4E0XS0d3iARz4c4Nm2VKpPsJ+DaWneK2SoF0+ePPnwCnmDPNMeYHERzA+wo9Tkxfljudy77usIoUQnLvbuO8wRJ7CpCjMEmOCf+MLzvcu7L711uHNyvne5ewQzbP/8gbnABJHzWzADm40eeuZmKRYfWpNaiY0RCZUtiYbUhNUxYpXGrUbvQskre/IME+jhiR1s79lSpciUAskPfAHzLyXFP8uyLBNEQ203qBe0L9gSF+DB1p1FHH9fcOoiqcfuNVNqglJLoUIsqmqjCjJL5FhjZZRCXN2JavYexRpSs0pINiao6SKtMxJc+mIuAzfk9ly8UrWMiYWaxWjdq3iu0bTFjEj91tVbrcipiVQKVZuP0rGoJE/UbGOYSSJ7rfcvPL6zlmeLRsGEsfSI1puGUEogCiE73wgNRw2jYe9FM3VhLeQlJPdU6uCKZhz/zSqh2+L5lauXMPUZhhD/aLg2LWiiKTTsrZuqYxicew7EvrQQXaoRteHqOCJ3bi3WXN2RMjeqhGBjgio+VBrVYL535i4T4A3YhqHQZ4de/1ZPGowIuQ2LFoll6CBrzGUoI2GVTrGb24nKiUyIM3PU2jJqy9ysEpJPLMuTJ3vH/fxyle/9z6dfRRRqBJ83p1+BID7qMANSvt66P73durg7vtztl3sGE1T2GZpTJH+ClmA+S8EEV8cQG8EMH3HFnACbcjD/egCTE8xhNH3R7siRHDtMYEe+bKC7+Gf5s2w2K1RWVq7Uu5sPHCutHKYeXwI=";
const OFFICIAL_GZIP: &str = "H4sIAAAAAAAAE6VVu47bSgwVgotFivsRiykDxTvDeQtBgHS3Txm44Aw5ayWyZEhysA/43wPZuVk3gWG407DQ4XmQ/Keqqn/vqur9XVW9u6uqV1HajifRvAqcJp6PX39KPc7tT171A/HynNoXFo2CWgylTDyLRkhRi7af+XFs5+fjX7rHYWznzVY04ut/X8A6UYsNThvRiJhzYck2hqyVo5K8TtmpEAEMpJg1JqkDxkSgwGOIwStiNJp8JE1W1CJ1Q/7x9diHUdFoaX7XJtF8ux1gfTgcDrXg7e7E5n8llmLbEz+tNvO2O9PCn2mh4BoxJBlG1KyYvDU6IKB3zjgTMaWUi0eIEVVUXvkI6Ez0RMZ4S6wwB7goxs0A64X1rts/tv3q+zT0Z7StO+MN8aoQOPLGZws6oglZqczkkaxXOQVlARA4UfAeog6I3kifAhXH4BJq0pdDcCvAiffI3YC0+j79ze1gr6EdjMwYwbGCzCFJ6Zw0RkpLKckAxcsSgNkl66N3hpzURNr5Ej3kHC9n/2aAI+1xf2Yz6HOX5XXxLpRCcpAxaRmAA+eUCGSJlu0SwiwVoc/GhEKJoKjIMQTlrScCc5nvzQDrZdCfOO9nTB2LZh73fKjFC4/DmwTyXAG4ynHWSWZjIIaSVVYmYknF5BCjKymCAY9sFC+tpqhNRhNtjCr5YCEFe1mBmwGO266q2p7H+f606z/tPp+eQ989f3rYfV6OwJZFs8jQ5ha7jy+7p4/Tcz9veG6zqMUW21405+vxz/SI5nyOarHvd5h/iEZ8ON2UWhTGeT8uO/bbq8jHOyOGsX1se+xWedhusSdRi7ylI+U33PVhfXh4uO/5J4/3JxuZTq2/mXq/mNXPvwATsvE09QYAAA==";

#[test]
fn spec_012_r7_official_asar_node_zlib_independent_fixtures() {
    use base64::Engine;
    for (encoded, hash) in [
        (
            OFFICIAL_BROTLI,
            "27a27e724a85ef63b102441cc20b1d2bf91c07c4d6ad3e77d42c4569764ec06f",
        ),
        (
            OFFICIAL_GZIP,
            "55d52d29490327992fd5de338334635cb1293f92fc03130a327804bc0ee10065",
        ),
    ] {
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(encoded)
            .unwrap();
        assert_eq!(format!("{:x}", Sha256::digest(&bytes)), hash);
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("official.zpx");
        fs::write(&path, &bytes).unwrap();
        assert!(inspect_legacy(&path).unwrap().entries[0].importable);
        assert_eq!(fs::read_dir(tmp.path()).unwrap().count(), 1);
        let out = tmp.path().join("out");
        import_legacy(&path, &out).unwrap();
        for (name, data) in [
            ("index.html", "<p>inert only</p>"),
            ("preload.js", "// never executed"),
            ("assets/native.node", "inert native"),
            ("run", "inert executable intent"),
            ("zero", ""),
        ] {
            assert_eq!(fs::read(out.join(name)).unwrap(), data.as_bytes());
        }
        assert!(out.join("empty").is_dir());
        let loaded = aitools_core::load_plugin_dir(&out).unwrap();
        assert_eq!(loaded.v1.unwrap().features[0].code, "original.command");
        assert_eq!(fs::read(path).unwrap(), bytes);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::metadata(out.join("run")).unwrap().permissions().mode() & 0o7777,
                0o755
            );
        }
    }
}
#[test]
fn spec_012_r7_zpx_brotli_gzip_readonly_roundtrip() {
    for gzip in [false, true] {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("plugin.ZPX");
        let bytes = compress(&basic_asar(), gzip);
        fs::write(&path, &bytes).unwrap();
        let before = Sha256::digest(&bytes);
        let report = inspect_legacy(&path).unwrap();
        assert!(report.entries[0].importable, "{report:?}");
        assert_eq!(report.source_kind, "zpx");
        assert_eq!(fs::read_dir(tmp.path()).unwrap().count(), 1);
        let out = tmp.path().join("out");
        let imported = import_legacy(&path, &out).unwrap();
        assert!(!imported.executed && !imported.registered && !imported.enabled);
        assert_eq!(fs::read(out.join("plugin.json")).unwrap(), MANIFEST);
        assert_eq!(
            fs::read(out.join("preload.js")).unwrap(),
            b"// never execute"
        );
        assert_eq!(
            aitools_core::load_plugin_dir(&out)
                .unwrap()
                .v1
                .unwrap()
                .features[0]
                .code,
            "unchanged"
        );
        assert_eq!(Sha256::digest(fs::read(&path).unwrap()), before);
    }
}
#[test]
fn spec_012_r7_zip_stored_deflate_directories_native_unpack_readback() {
    for deflate in [false, true] {
        for descriptor in [false, true] {
            let tmp = tempfile::tempdir().unwrap();
            let path = tmp.path().join("plugin.zip");
            let bytes = zip(&files(), deflate, descriptor);
            fs::write(&path, &bytes).unwrap();
            let report = inspect_legacy(&path).unwrap();
            assert!(report.entries[0].importable, "{report:?}");
            assert!(report.entries[0].risks.join(";").contains("native"));
            assert_eq!(fs::read_dir(tmp.path()).unwrap().count(), 1);
            let out = tmp.path().join("out");
            import_legacy(&path, &out).unwrap();
            for (name, data, _) in files() {
                if name.ends_with('/') {
                    assert!(out.join(name).is_dir());
                } else {
                    assert_eq!(fs::read(out.join(name)).unwrap(), data);
                }
            }
            assert_eq!(
                aitools_core::load_plugin_dir(&out)
                    .unwrap()
                    .v1
                    .unwrap()
                    .features[0]
                    .code,
                "unchanged"
            );
            assert_eq!(
                Sha256::digest(fs::read(path).unwrap()),
                Sha256::digest(bytes)
            );
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                assert_eq!(
                    fs::metadata(out.join("preload.js"))
                        .unwrap()
                        .permissions()
                        .mode()
                        & 0o7777,
                    0o755
                );
            }
        }
    }
}
#[test]
fn spec_012_r7_zip_duplicates_case_parent_reserved_and_unsafe_paths() {
    for name in [
        "plugin.json",
        "PLUGIN.JSON",
        "native",
        "Native/other",
        "native/",
        "AITOOLS.MANIFEST.JSON",
        "../escape",
        "/root",
        "a//b",
        "a/./b",
        "C:/x",
        "a\\b",
        "CON",
        "name.",
        "x ",
        "中文",
    ] {
        let mut items = files();
        items.push((name, b"", 0o100644));
        rejected(&zip(&items, false, false), "zip");
    }
    for mode in [0o120777, 0o060600, 0o010600, 0o020600] {
        let mut items = files();
        items.push(("special", b"", mode));
        rejected(&zip(&items, false, false), "zip");
    }
    // Reverse order must not hide a file/implicit-directory or case collision.
    for (a, b) in [
        ("parent", "parent/file"),
        ("A/file", "a/other"),
        ("p/file", "p/"),
    ] {
        let mut items = files();
        items.extend([(a, b"".as_slice(), 0o100644), (b, b"".as_slice(), 0o100644)]);
        rejected(&zip(&items, false, false), "zip");
        items.reverse();
        rejected(&zip(&items, false, false), "zip");
    }
}
#[test]
fn spec_012_r7_zpx_truncated_trailing_multistream_and_external_refused() {
    for gzip in [false, true] {
        let good = compress(&basic_asar(), gzip);
        for cut in [0, 1, good.len() / 2, good.len() - 1] {
            rejected(&good[..cut], "zpx");
        }
        let mut bad = good.clone();
        bad.push(0);
        rejected(&bad, "zpx");
        let mut bad = good.clone();
        bad.extend(&good);
        rejected(&bad, "zpx");
        for header in [
            json!({"files":{"plugin.json":{"size":1,"unpacked":true}}}),
            json!({"files":{"dir":{"files":{},"unpacked":true}}}),
            json!({"files":{"AITOOLS.MANIFEST.JSON":{"size":0,"offset":"0"}}}),
        ] {
            rejected(&compress(&asar(&header, b""), gzip), "zpx");
        }
    }
}
#[test]
fn spec_012_r7_zpx_shared_asar_paths_ranges_and_integrity() {
    let base = json!({"files":{
        "plugin.json":{"size":MANIFEST.len(),"offset":"0"},
        "index.html":{"size":10,"offset":MANIFEST.len().to_string()},
        "preload.js":{"size":16,"offset":(MANIFEST.len()+10).to_string()}
    }});
    let mut payload = MANIFEST.to_vec();
    payload.extend(b"inert html// never execute");
    for name in [
        "../escape",
        "AITOOLS.MANIFEST.JSON",
        "INDEX.HTML",
        "CON",
        "中文",
    ] {
        let mut header = base.clone();
        header["files"][name] = json!({"size":0,"offset":"0"});
        rejected(&compress(&asar(&header, &payload), false), "zpx");
    }
    for entry in [
        json!({"size":1,"offset":"18446744073709551615"}),
        json!({"size":268435457,"offset":"0"}),
        json!({"link":"index.html"}),
        json!({"files":{},"size":0,"offset":"0"}),
        json!({"size":10,"offset":MANIFEST.len().to_string(),"integrity":{
            "algorithm":"SHA256","hash":"0".repeat(64),"blockSize":4194304,"blocks":["0".repeat(64)]}}),
    ] {
        let mut header = base.clone();
        header["files"]["index.html"] = entry;
        rejected(&compress(&asar(&header, &payload), false), "zpx");
    }
    // A same-name JSON entry must not silently overwrite an earlier declaration.
    let duplicate = br#"{"files":{"plugin.json":{"size":0,"offset":"0"},"plugin.json":{"size":0,"offset":"0"}}}"#;
    let aligned = (duplicate.len() + 3) & !3;
    let mut bytes = Vec::new();
    for n in [4, aligned + 8, aligned + 4, duplicate.len()] {
        bytes.extend((n as u32).to_le_bytes());
    }
    bytes.extend(duplicate);
    bytes.resize(16 + aligned, 0);
    rejected(&compress(&bytes, false), "zpx");
}
#[test]
fn spec_012_r7_zip_crc_lengths_flags_multidisk_zip64_truncation() {
    let good = zip(&files(), true, false);
    let central = good.windows(4).position(|s| s == b"PK\x01\x02").unwrap();
    for (offset, value) in [
        (central + 16, 0u8),
        (central + 20, 0),
        (central + 24, 0),
        (central + 8, 1),
        (central + 10, 99),
        (central + 34, 1),
        (good.len() - 18, 1),
        (good.len() - 12, 255),
    ] {
        let mut bad = good.clone();
        bad[offset] = value;
        rejected(&bad, "zip");
    }
    for cut in [0, 1, good.len() / 2, good.len() - 1] {
        rejected(&good[..cut], "zip");
    }
    let mut bad = good.clone();
    bad.extend(b"trailing");
    rejected(&bad, "zip");
    let mut bad = good.clone();
    bad[central + 24..central + 28].copy_from_slice(&u32::MAX.to_le_bytes());
    rejected(&bad, "zip");
    // Stored payload corruption with unchanged CRC.
    let mut bad = zip(&files(), false, false);
    bad[30 + "plugin.json".len()] ^= 1;
    rejected(&bad, "zip");
}
#[test]
fn spec_012_r7_zip_observed_stream_eof_crc_and_bomb_bounds() {
    rejected(
        &zip_payloads(&files(), true, false, |data| data.push(0)),
        "zip",
    );
    rejected(
        &zip_payloads(&files(), true, false, |data| data.extend(data.clone())),
        "zip",
    );
    rejected(
        &zip_payloads(&files(), true, false, |data| {
            data.pop();
        }),
        "zip",
    );
    // CRC is deliberately wrong in BOTH headers, so only actual CRC verification catches it.
    let mut bytes = zip(&files(), true, false);
    let central = bytes.windows(4).position(|b| b == b"PK\x01\x02").unwrap();
    bytes[14] ^= 1;
    bytes[central + 16] ^= 1;
    rejected(&bytes, "zip");
    // Both declarations lie identically, but the actual inflater output is larger.
    let large = vec![0; 2 * 1024 * 1024];
    let mut items = files();
    items.push(("bomb", &large, 0o100644));
    let good = zip(&items, true, false);
    let central = good.windows(4).rposition(|b| b == b"PK\x01\x02").unwrap();
    let local = u32::from_le_bytes(good[central + 42..central + 46].try_into().unwrap()) as usize;
    for size in [1u32, 256 * 1024 * 1024 + 1] {
        let mut bad = good.clone();
        bad[central + 24..central + 28].copy_from_slice(&size.to_le_bytes());
        bad[local + 22..local + 26].copy_from_slice(&size.to_le_bytes());
        rejected(&bad, "zip");
    }
    let manifest = vec![b' '; 1024 * 1024 + 1];
    let mut items = files();
    items[0].1 = &manifest;
    rejected(&zip(&items, true, false), "zip");
    let deep = format!("{}file", "d/".repeat(32));
    let mut items = files();
    items.push((&deep, b"", 0o100644));
    rejected(&zip(&items, false, false), "zip");
    let names: Vec<_> = (0..10001).map(|n| format!("f{n}")).collect();
    let items: Vec<_> = names
        .iter()
        .map(|name| (name.as_str(), b"".as_slice(), 0o100644))
        .collect();
    rejected(&zip(&items, false, false), "zip");
}
#[test]
fn spec_012_r7_zpx_actual_264_mib_bomb_and_header_bounds() {
    // Stream the compressor so the test never allocates the uncompressed bomb.
    let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    let chunk = [0u8; 1024 * 1024];
    for _ in 0..265 {
        encoder.write_all(&chunk).unwrap();
    }
    let bytes = encoder.finish().unwrap();
    assert!(bytes.len() < 2 * 1024 * 1024);
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("bomb.zpx");
    fs::write(&path, &bytes).unwrap();
    let report = inspect_legacy(&path).unwrap();
    assert!(report.errors.join(";").contains("byte limit"), "{report:?}");
    assert_eq!(fs::read_dir(tmp.path()).unwrap().count(), 1);
    let mut bad = basic_asar();
    bad[4..8].copy_from_slice(&(8 * 1024 * 1024 + 4u32).to_le_bytes());
    rejected(&compress(&bad, false), "zpx");
    let mut bad = basic_asar();
    bad.push(0);
    rejected(&compress(&bad, false), "zpx");
}
#[cfg(unix)]
#[test]
fn spec_012_r7_packages_readonly_input_and_symlink_roots() {
    use std::os::unix::fs::{symlink, PermissionsExt};
    for (ext, bytes) in [
        ("zip", zip(&files(), true, false)),
        ("zpx", compress(&basic_asar(), false)),
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("readonly");
        fs::create_dir(&root).unwrap();
        let path = root.join(format!("fixture.{ext}"));
        fs::write(&path, &bytes).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o444)).unwrap();
        fs::set_permissions(&root, fs::Permissions::from_mode(0o555)).unwrap();
        let report = inspect_legacy(&path).unwrap();
        assert!(report.entries[0].importable, "{report:?}");
        assert_eq!(fs::read_dir(&root).unwrap().count(), 1);
        let out = tmp.path().join("out");
        import_legacy(&path, &out).unwrap();
        let link = tmp.path().join(format!("link.{ext}"));
        symlink(&path, &link).unwrap();
        assert!(!inspect_legacy(&link).unwrap().entries[0].importable);
        assert_eq!(fs::read(&path).unwrap(), bytes);
        fs::set_permissions(&root, fs::Permissions::from_mode(0o755)).unwrap();
    }
}
#[test]
fn spec_012_r7_reserved_device_aliases_across_zip_zpx_asar() {
    for name in [
        "CON .txt",
        "COM1 .txt",
        "lpt9 .log",
        "CONIN$",
        "CONOUT$",
        "conin$.txt",
    ] {
        let mut items = files();
        items.push((name, b"inert", 0o100644));
        rejected(&zip(&items, false, false), "zip");
        let mut payload = MANIFEST.to_vec();
        payload.extend(b"inert html// never execute");
        let mut header = json!({"files":{
            "plugin.json":{"size":MANIFEST.len(),"offset":"0"},
            "index.html":{"size":10,"offset":MANIFEST.len().to_string()},
            "preload.js":{"size":16,"offset":(MANIFEST.len()+10).to_string()}
        }});
        header["files"][name] = json!({"size":0,"offset":"0"});
        let archive = asar(&header, &payload);
        rejected(&archive, "asar");
        for gzip in [false, true] {
            rejected(&compress(&archive, gzip), "zpx");
        }
    }
}

#[test]
fn spec_012_r7_zip_rejects_link_extras_reparse_and_device_attributes() {
    let mut payload = Vec::new();
    u16le(&mut payload, 0o120777);
    u32le(&mut payload, 10);
    u16le(&mut payload, 0);
    u16le(&mut payload, 0);
    payload.extend(b"index.html");
    let mut extra = Vec::new();
    u16le(&mut extra, 0x756e);
    u16le(&mut extra, (payload.len() + 4) as u16);
    u32le(&mut extra, crc(&payload));
    extra.extend(payload);
    for field in [extra, vec![0xef, 0xbe, 0, 0]] {
        rejected(
            &zip_metadata(&files(), false, false, &field, None, |_| {}),
            "zip",
        );
    }
    for attrs in [0x400, 0x40, (0o100644 << 16) | 0x400] {
        rejected(
            &zip_metadata(&files(), false, false, &[], Some(attrs), |_| {}),
            "zip",
        );
    }
    // Ordinary timestamp metadata remains accepted, but is not applied to output files.
    let timestamp = [0x55, 0x54, 5, 0, 1, 0, 0, 0, 0];
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("timestamp.zip");
    fs::write(
        &path,
        zip_metadata(&files(), false, false, &timestamp, None, |_| {}),
    )
    .unwrap();
    assert!(inspect_legacy(&path).unwrap().entries[0].importable);
}

#[test]
fn spec_012_r7_existing_target_overlap_and_unsupported_extensions() {
    for (ext, bytes) in [
        ("zip", zip(&files(), false, false)),
        ("zpx", compress(&basic_asar(), false)),
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join(format!("source.{ext}"));
        fs::write(&path, &bytes).unwrap();
        let out = tmp.path().join("out");
        fs::create_dir(&out).unwrap();
        fs::write(out.join("keep"), b"keep").unwrap();
        assert!(import_legacy(&path, &out).is_err());
        assert_eq!(fs::read(out.join("keep")).unwrap(), b"keep");
        assert!(import_legacy(&path, &path).is_err());
        assert!(import_legacy(&path, tmp.path()).is_err());
        assert_eq!(fs::read(&path).unwrap(), bytes);
    }
    for ext in ["upx", "tgz"] {
        rejected(&zip(&files(), false, false), ext);
    }
}

#[test]
fn spec_012_r7a_upx_upxs_do_not_sniff_supported_containers() {
    for (format, bytes) in [("zip", zip(&files(), false, false)), ("asar", basic_asar())] {
        let tmp = tempfile::tempdir().unwrap();
        let supported = tmp.path().join(format!("baseline.{format}"));
        fs::write(&supported, &bytes).unwrap();
        assert!(inspect_legacy(&supported).unwrap().entries[0].importable);
        for (extension, expected) in [
            ("upxs", "unsupported_upxs"),
            ("UPXS", "unsupported_upxs"),
            ("UpXs", "unsupported_upxs"),
            ("upx", "unsupported_upx"),
            ("UPX", "unsupported_upx"),
            ("UpX", "unsupported_upx"),
        ] {
            let path = tmp.path().join(format!("renamed.{extension}"));
            fs::write(&path, &bytes).unwrap();
            let before = Sha256::digest(fs::read(&path).unwrap());
            let report = inspect_legacy(&path).unwrap();
            assert_eq!(report.source_kind, expected, "{format} as {extension}");
            assert_eq!(report.entries[0].kind, expected);
            assert!(!report.entries[0].importable);
            assert!(!report.entries[0].manifest_loadable);
            assert!(!report.runtime_compatibility_verified);
            assert!(report.warnings.join(";").contains("does not execute"));
            let target = tmp.path().join("out");
            let error = import_legacy(&path, &target).unwrap_err().to_string();
            assert!(error.contains("unsupported input"), "{error}");
            assert!(error.contains(expected), "{error}");
            assert!(error.contains("not executed"), "{error}");
            assert!(error.contains("To proceed"), "{error}");
            assert!(!target.exists());
            assert_eq!(before, Sha256::digest(fs::read(&path).unwrap()));
            fs::remove_file(path).unwrap();
        }
    }
}

// `.atp` is this repository's own pack format (`pack_plugin`, SPEC-009-R1), not a zTools
// package. Preflight verifies the declared file set and per-file SHA-256 digests only.
const ATP_MANIFEST: &[u8] = br#"{"name":"atp-fixture","main":"index.html"}"#;
fn pack_manifest(plugin_id: &str, entries: &[(&str, &[u8])], signature: Option<&str>) -> Vec<u8> {
    let files: Vec<Value> = entries
        .iter()
        .map(
            |(path, bytes)| json!({"path": path, "sha256": format!("{:x}", Sha256::digest(bytes))}),
        )
        .collect();
    serde_json::to_vec(&json!({"pluginId": plugin_id, "files": files, "signature": signature}))
        .unwrap()
}
fn atp_items<'a>(
    signature: &'a [u8],
    extra: Option<(&'a str, &'a [u8])>,
) -> Vec<(&'a str, &'a [u8], u32)> {
    let mut items: Vec<(&str, &[u8], u32)> = vec![
        ("plugin.json", ATP_MANIFEST, 0o100644),
        ("index.html", b"inert html", 0o100644),
        ("ATTOOLS-SIGNATURE.json", signature, 0o100644),
    ];
    if let Some((name, bytes)) = extra {
        items.push((name, bytes, 0o100644));
    }
    items
}

#[test]
fn spec_012_r7_atp_pack_readonly_preflight_and_safe_import() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("plugin");
    fs::create_dir_all(dir.join("native")).unwrap();
    fs::write(dir.join("plugin.json"), ATP_MANIFEST).unwrap();
    fs::write(dir.join("index.html"), b"inert html").unwrap();
    fs::write(dir.join("preload.js"), b"// never execute").unwrap();
    fs::write(dir.join("native/addon.node"), b"inert native").unwrap();
    let key = tmp.path().join("dev.key");
    fs::write(&key, b"test-signing-key").unwrap();
    for (name, sign) in [("unsigned.atp", None), ("signed.atp", Some(key.as_path()))] {
        let archive = tmp.path().join(name);
        assert_eq!(
            aitools_cli::pack_plugin(&dir, &archive, sign).unwrap(),
            "atp-fixture"
        );
        let before = fs::read(&archive).unwrap();
        let report = inspect_legacy(&archive).unwrap();
        let entry = &report.entries[0];
        assert_eq!(entry.kind, "atp", "{report:?}");
        assert!(entry.importable, "{report:?}");
        assert_eq!(entry.plugin_id.as_deref(), Some("atp-fixture"));
        // Authenticity is never claimed: only per-file digests are verified.
        assert!(
            entry
                .risks
                .iter()
                .any(|risk| risk.contains("does NOT verify authenticity")
                    || risk.contains("integrity only")),
            "{entry:?}"
        );
        let out = tmp.path().join(format!("out-{name}"));
        import_legacy(&archive, &out).unwrap();
        assert!(out.join("plugin.json").is_file());
        assert!(out.join("index.html").is_file());
        assert!(out.join("native/addon.node").is_file());
        // Packaging metadata is retained byte-for-byte and stays inert.
        assert!(out.join("ATTOOLS-SIGNATURE.json").is_file());
        assert_eq!(fs::read(&archive).unwrap(), before);
    }
}

#[test]
fn spec_012_r7_atp_pack_manifest_must_match_archive_exactly() {
    let html: &[u8] = b"inert html";
    let digest = |bytes: &[u8]| format!("{:x}", Sha256::digest(bytes));
    let good = pack_manifest(
        "atp-fixture",
        &[("plugin.json", ATP_MANIFEST), ("index.html", html)],
        None,
    );
    // Baseline: the same hand-built pack is importable, so each negative below is specific.
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("good.atp");
    fs::write(&path, zip(&atp_items(&good, None), false, false)).unwrap();
    assert!(inspect_legacy(&path).unwrap().entries[0].importable);

    let wrong_digest = serde_json::to_vec(&json!({"pluginId":"atp-fixture","files":[
        {"path":"plugin.json","sha256":digest(ATP_MANIFEST)},
        {"path":"index.html","sha256":"0".repeat(64)}],"signature":null}))
    .unwrap();
    rejected(&zip(&atp_items(&wrong_digest, None), false, false), "atp");
    // Undeclared archive member.
    rejected(
        &zip(
            &atp_items(&good, Some(("extra.txt", b"inert"))),
            false,
            false,
        ),
        "atp",
    );
    // Declared member that the archive does not contain.
    let absent = serde_json::to_vec(&json!({"pluginId":"atp-fixture","files":[
        {"path":"plugin.json","sha256":digest(ATP_MANIFEST)},
        {"path":"index.html","sha256":digest(html)},
        {"path":"absent.txt","sha256":"0".repeat(64)}],"signature":null}))
    .unwrap();
    rejected(&zip(&atp_items(&absent, None), false, false), "atp");
    // Unknown member, duplicate member, wrong types and a non-string signature.
    for raw in [
        &br#"{"pluginId":"atp-fixture","files":[],"signature":null,"extra":1}"#[..],
        &br#"{"pluginId":"atp-fixture","pluginId":"other","files":[],"signature":null}"#[..],
        &br#"{"pluginId":"atp-fixture","files":"nope","signature":null}"#[..],
        &br#"{"pluginId":"atp-fixture","files":[],"signature":5}"#[..],
        &br#"{"pluginId":"","files":[],"signature":null}"#[..],
        &br#"{"pluginId":"atp-fixture","files":[]}"#[..],
    ] {
        rejected(&zip(&atp_items(raw, None), false, false), "atp");
    }
    // Uppercase digests and duplicate declared paths are refused, not normalized.
    let upper = serde_json::to_vec(&json!({"pluginId":"atp-fixture","files":[
        {"path":"plugin.json","sha256":digest(ATP_MANIFEST).to_ascii_uppercase()},
        {"path":"index.html","sha256":digest(html)}],"signature":null}))
    .unwrap();
    rejected(&zip(&atp_items(&upper, None), false, false), "atp");
    let duplicate = serde_json::to_vec(&json!({"pluginId":"atp-fixture","files":[
        {"path":"plugin.json","sha256":digest(ATP_MANIFEST)},
        {"path":"plugin.json","sha256":digest(ATP_MANIFEST)},
        {"path":"index.html","sha256":digest(html)}],"signature":null}))
    .unwrap();
    rejected(&zip(&atp_items(&duplicate, None), false, false), "atp");
    // Pack identity must agree with the plugin manifest it carries.
    let mismatch = pack_manifest(
        "other-id",
        &[("plugin.json", ATP_MANIFEST), ("index.html", html)],
        None,
    );
    rejected(&zip(&atp_items(&mismatch, None), false, false), "atp");
    // A plain ZIP renamed to .atp is not an aitools pack.
    rejected(&zip(&files(), false, false), "atp");
}
