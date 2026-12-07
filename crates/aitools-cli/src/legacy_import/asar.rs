//! Bounded ASAR reader, based on @electron/asar 4.1.0 disk/filesystem/pickle/integrity.
//! Does not execute JS or unpack to disk during inspection. Packed ranges may alias.
use std::collections::{BTreeMap, BTreeSet};
use std::io::{Seek, SeekFrom};

use super::asar_integrity::{transfer, Integrity};
use super::*;
use serde::{de::MapAccess, Deserialize, Deserializer};

const MAX_HEADER_BYTES: u64 = 8 * 1024 * 1024;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Header {
    #[serde(deserialize_with = "unique_files")]
    files: BTreeMap<String, Entry>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    #[serde(default, deserialize_with = "optional_files")]
    files: Option<BTreeMap<String, Entry>>,
    size: Option<u64>,
    offset: Option<String>,
    unpacked: Option<bool>,
    executable: Option<bool>,
    integrity: Option<Integrity>,
    link: Option<String>,
}
fn unique_files<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> std::result::Result<BTreeMap<String, Entry>, D::Error> {
    struct Visitor;
    impl<'de> serde::de::Visitor<'de> for Visitor {
        type Value = BTreeMap<String, Entry>;
        fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("unique ASAR files map")
        }
        fn visit_map<A: MapAccess<'de>>(
            self,
            mut map: A,
        ) -> std::result::Result<Self::Value, A::Error> {
            let mut files = BTreeMap::new();
            while let Some(name) = map.next_key::<String>()? {
                if files.contains_key(&name) {
                    return Err(serde::de::Error::custom("duplicate ASAR path key"));
                }
                files.insert(name, map.next_value()?);
            }
            Ok(files)
        }
    }
    deserializer.deserialize_map(Visitor)
}
fn optional_files<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> std::result::Result<Option<BTreeMap<String, Entry>>, D::Error> {
    unique_files(deserializer).map(Some)
}

struct Member {
    relative: PathBuf,
    // None for directories; packed offsets are absolute positions in the archive.
    size: Option<u64>,
    offset: Option<u64>,
    executable: bool,
    integrity: Option<Integrity>,
}
pub(super) struct Archive {
    pub(super) sidecar: PathBuf,
    sidecar_plan: Option<Box<Plan>>,
    members: Vec<Member>,
    // ZPX shares exactly the same header/range/integrity parser, without a sidecar.
    memory: Option<Vec<u8>>,
}

pub(super) fn sidecar_archive(path: &Path) -> Option<PathBuf> {
    let normalized = normalized(path);
    let name = normalized.file_name()?.to_str()?;
    let archive = name.strip_suffix(".unpacked")?;
    archive
        .to_ascii_lowercase()
        .ends_with(".asar")
        .then(|| normalized.with_file_name(archive))
}
fn sidecar_path(archive: &Path) -> PathBuf {
    let mut name = archive.as_os_str().to_os_string();
    name.push(".unpacked");
    PathBuf::from(name)
}

// A conservative portable subset avoids Unicode normalization ambiguities without
// inventing a partial Unicode normalizer or adding a dependency. Non-ASCII names
// are refused explicitly (not renamed). Windows aliases/devices are refused too.
/// Enforce the portable ASCII component policy shared by ASAR and ZIP.
pub(super) fn safe_component(name: &str) -> Result<()> {
    // Windows device aliases ignore trailing spaces and the first extension, so
    // "CON .txt" and "COM1 .log" resolve to reserved device names as well.
    let stem = name
        .split('.')
        .next()
        .unwrap_or("")
        .trim_end_matches(' ')
        .to_ascii_uppercase();
    if name.is_empty()
        || !name.is_ascii()
        || name == "."
        || name == ".."
        || name.ends_with(['.', ' '])
        || name
            .bytes()
            .any(|b| b < 32 || b == 127 || b"/\\:*?\"<>|".contains(&b))
        || matches!(
            stem.as_str(),
            "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
        )
        || (stem.len() == 4
            && (stem.starts_with("COM") || stem.starts_with("LPT"))
            && matches!(stem.as_bytes()[3], b'1'..=b'9'))
    {
        return Err(refusal(format!(
            "unsafe/non-portable archive path component (ASCII required): {name:?}"
        )));
    }
    Ok(())
}
fn header(file: &mut impl Read, len: u64) -> Result<(Header, u64)> {
    let mut prefix = [0u8; 8];
    file.read_exact(&mut prefix)
        .map_err(|e| refusal(format!("truncated ASAR size Pickle: {e}")))?;
    let payload = u32::from_le_bytes([prefix[0], prefix[1], prefix[2], prefix[3]]);
    let size = u32::from_le_bytes([prefix[4], prefix[5], prefix[6], prefix[7]]) as u64;
    if payload != 4 || !(8..=MAX_HEADER_BYTES).contains(&size) || !size.is_multiple_of(4) {
        return Err(refusal("invalid ASAR size Pickle/header byte limit"));
    }
    let start = 8 + size;
    if start > len {
        return Err(refusal("truncated ASAR header"));
    }
    let mut bytes = vec![0; size as usize];
    file.read_exact(&mut bytes)?;
    let payload = u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]) as usize;
    let string_len = i32::from_le_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]);
    if payload != bytes.len() - 4 || string_len < 0 {
        return Err(refusal("invalid ASAR header Pickle"));
    }
    let string_len = string_len as usize;
    let padded = string_len
        .checked_add(3)
        .ok_or_else(|| refusal("ASAR header overflow"))?
        & !3;
    if padded + 8 != bytes.len() || bytes[8 + string_len..].iter().any(|b| *b != 0) {
        return Err(refusal("invalid ASAR string Pickle length/padding"));
    }
    let parsed = serde_json::from_slice(&bytes[8..8 + string_len])
        .map_err(|e| refusal(format!("invalid ASAR header JSON: {e}")))?;
    Ok((parsed, start))
}

impl Archive {
    fn flatten(
        &mut self,
        files: BTreeMap<String, Entry>,
        parent: &Path,
        start: u64,
        archive_len: u64,
        budget: &mut Budget,
        report: &mut LegacyEntryReport,
    ) -> Result<()> {
        let mut names = BTreeSet::new();
        for (name, entry) in files {
            budget.entry()?;
            if parent.components().count() + 1 > budget.limits.max_depth {
                return Err(refusal("ASAR depth limit exceeded"));
            }
            safe_component(&name)?;
            if !names.insert(name.to_ascii_lowercase()) {
                return Err(refusal("colliding ASAR paths (case-insensitive)"));
            }
            let relative = parent.join(name);
            if entry.link.is_some() {
                return Err(refusal("ASAR link refused"));
            }
            if self.memory.is_some() && entry.unpacked.unwrap_or(false) {
                return Err(refusal(
                    "ZPX must be self-contained; external unpacked declaration refused",
                ));
            }
            if let Some(children) = entry.files {
                if entry.size.is_some()
                    || entry.offset.is_some()
                    || entry.integrity.is_some()
                    || entry.executable.is_some()
                {
                    return Err(refusal("ambiguous ASAR directory/special entry"));
                }
                self.members.push(Member {
                    relative: relative.clone(),
                    size: None,
                    offset: None,
                    executable: false,
                    integrity: None,
                });
                self.flatten(children, &relative, start, archive_len, budget, report)?;
                continue;
            }
            let size = entry
                .size
                .ok_or_else(|| refusal("ASAR file requires integer size; special entry refused"))?;
            budget.bytes(size)?;
            let offset = if entry.unpacked.unwrap_or(false) {
                if entry.offset.is_some() {
                    return Err(refusal("ambiguous unpacked ASAR offset"));
                }
                None
            } else {
                let raw = entry
                    .offset
                    .ok_or_else(|| refusal("ASAR packed file requires offset"))?;
                if raw.is_empty() || !raw.bytes().all(|c| c.is_ascii_digit()) {
                    return Err(refusal("invalid ASAR offset"));
                }
                let offset = raw
                    .parse::<u64>()
                    .map_err(|_| refusal("ASAR offset overflow"))?;
                let offset = start
                    .checked_add(offset)
                    .ok_or_else(|| refusal("ASAR range overflow"))?;
                let end = offset
                    .checked_add(size)
                    .ok_or_else(|| refusal("ASAR range overflow"))?;
                if end > archive_len {
                    return Err(refusal("ASAR packed range exceeds archive"));
                }
                Some(offset)
            };
            report.files += 1;
            report.total_bytes += size;
            if relative
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("node"))
            {
                report.risks.push(format!(
                    "native .node addon requires manual review; not executed: {}",
                    relative.display()
                ));
            }
            self.members.push(Member {
                relative,
                size: Some(size),
                offset,
                executable: entry.executable.unwrap_or(false),
                integrity: entry.integrity,
            });
        }
        Ok(())
    }
    pub(super) fn contains_file(&self, relative: &Path) -> bool {
        self.members
            .iter()
            .any(|m| m.relative == relative && m.size.is_some())
    }
    /// Declared size of one validated ordinary member, if present.
    pub(super) fn member_size(&self, relative: &Path) -> Option<u64> {
        self.members
            .iter()
            .find(|m| m.relative == relative && m.size.is_some())
            .and_then(|m| m.size)
    }
    /// Static-review read of one validated member; integrity and identity rechecks apply.
    pub(super) fn member_bytes(&self, plan: &Plan, relative: &Path) -> Result<Option<Vec<u8>>> {
        let Some(member) = self
            .members
            .iter()
            .find(|m| m.relative == relative && m.size.is_some())
        else {
            return Ok(None);
        };
        let mut bytes = Vec::new();
        self.read_member(plan, member, &mut bytes)?;
        Ok(Some(bytes))
    }
    /// Whether this archive reserves an adjacent sidecar rather than memory only.
    pub(super) fn has_external_backing(&self) -> bool {
        self.memory.is_none()
    }
    pub(super) fn recheck(&self) -> Result<()> {
        if self.memory.is_some() {
            return Ok(());
        }
        match &self.sidecar_plan {
            Some(plan) => recheck_plan(plan),
            None => match fs::symlink_metadata(&self.sidecar) {
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
                _ => Err(refusal("sidecar changed since inspection")),
            },
        }
    }
    fn unpacked_node(&self, relative: &Path) -> Result<&Node> {
        self.sidecar_plan
            .as_ref()
            .and_then(|p| {
                p.nodes
                    .iter()
                    .find(|n| n.relative == relative && n.metadata.is_file())
            })
            .ok_or_else(|| refusal(format!("missing sidecar file: {}", relative.display())))
    }
    fn read_member(&self, plan: &Plan, member: &Member, output: &mut dyn Write) -> Result<()> {
        let size = member
            .size
            .ok_or_else(|| refusal("cannot read ASAR directory"))?;
        if let Some(bytes) = &self.memory {
            let offset = member
                .offset
                .ok_or_else(|| refusal("external ZPX member refused"))?;
            let mut input = std::io::Cursor::new(bytes);
            input.set_position(offset);
            return transfer(&mut input, output, size, member.integrity.as_ref());
        }
        let (mut input, expected, path) = if let Some(offset) = member.offset {
            let mut input = open_checked(&plan.root, &plan.root_metadata)?;
            input.seek(SeekFrom::Start(offset))?;
            (input, &plan.root_metadata, plan.root.clone())
        } else {
            let node = self.unpacked_node(&member.relative)?;
            let path = self.sidecar.join(&member.relative);
            (open_checked(&path, &node.metadata)?, &node.metadata, path)
        };
        transfer(&mut input, output, size, member.integrity.as_ref())?;
        ensure_unchanged(expected, &input.metadata()?)?;
        ensure_unchanged(expected, &fs::symlink_metadata(path)?)
    }
    pub(super) fn copy(&self, plan: &Plan, target: &Path) -> Result<()> {
        recheck_plan(plan)?;
        for member in &self.members {
            let output = target.join(&member.relative);
            if member.size.is_none() {
                fs::create_dir(output)?;
                continue;
            }
            let mut file = OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(output)?;
            self.read_member(plan, member, &mut file)?;
            file.flush()?;
            let executable = member.executable
                || (member.offset.is_none()
                    && executable(&self.unpacked_node(&member.relative)?.metadata));
            set_safe_permissions(&file, executable)?;
        }
        recheck_plan(plan)
    }
}

pub(super) fn inspect(
    source: &Path,
    budget: &mut Budget,
    report: &mut LegacyEntryReport,
) -> Result<Plan> {
    let selected = normalized(source);
    let archive_path = sidecar_archive(&selected).unwrap_or(selected);
    if !matches!(kind(&archive_path), Ok("asar")) {
        return Err(refusal(
            "orphan sidecar: adjacent regular .asar archive is required",
        ));
    }
    // Resolve only the parent alias (e.g. macOS /var), never the artifact itself.
    let parent = fs::canonicalize(
        archive_path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new(".")),
    )?;
    let root = parent.join(
        archive_path
            .file_name()
            .ok_or_else(|| refusal("ASAR filename required"))?,
    );
    let root_metadata = fs::symlink_metadata(&root)?;
    let mut file = open_checked(&root, &root_metadata)?;
    let (header, start) = header(&mut file, root_metadata.len())?;
    let mut archive = Archive {
        sidecar: sidecar_path(&root),
        sidecar_plan: None,
        members: Vec::new(),
        memory: None,
    };
    archive.flatten(
        header.files,
        Path::new(""),
        start,
        root_metadata.len(),
        budget,
        report,
    )?;
    match fs::symlink_metadata(&archive.sidecar) {
        Ok(meta) => {
            if meta.file_type().is_symlink() {
                return Err(refusal("sidecar root symbolic link refused"));
            }
            if !meta.is_dir() {
                return Err(refusal(
                    "sidecar root must be a directory; special file refused",
                ));
            }
            let mut sidecar = Plan {
                root: archive.sidecar.clone(),
                root_metadata: meta,
                nodes: Vec::new(),
                archive: None,
                package: None,
            };
            // Count sidecar traversal against the same entry limit, but avoid charging
            // declared bytes twice. Extra files are rejected before reading their data.
            let mut side_report = LegacyEntryReport::new(&sidecar.root, "asar_sidecar");
            let mut side_budget = Budget::new(LegacyLimits {
                max_entries: budget.limits.max_entries.saturating_sub(budget.entries),
                ..budget.limits
            });
            let walked = walk(
                &mut sidecar,
                Path::new(""),
                0,
                &mut side_budget,
                &mut side_report,
            );
            budget.entries += side_budget.entries;
            walked?;
            if !side_report.errors.is_empty() {
                return Err(refusal(side_report.errors.join("; ")));
            }
            for node in &sidecar.nodes {
                let declared = archive.members.iter().any(|m| {
                    if node.metadata.is_file() {
                        m.relative == node.relative && m.size.is_some() && m.offset.is_none()
                    } else {
                        m.relative.starts_with(&node.relative) && m.offset.is_none()
                    }
                });
                if !declared {
                    return Err(refusal(format!(
                        "undeclared sidecar entry refused: {}",
                        node.relative.display()
                    )));
                }
            }
            archive.sidecar_plan = Some(Box::new(sidecar));
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
        Err(e) => return Err(e.into()),
    }
    finish(
        Plan {
            root,
            root_metadata,
            nodes: Vec::new(),
            archive: Some(archive),
            package: None,
        },
        budget,
        report,
    )
}

/// Validate an in-memory ASAR using the same parser and hashes, refusing sidecars.
pub(super) fn inspect_memory(
    mut plan: Plan,
    bytes: Vec<u8>,
    budget: &mut Budget,
    report: &mut LegacyEntryReport,
) -> Result<Plan> {
    let len = bytes.len() as u64;
    let (header, start) = header(&mut bytes.as_slice(), len)?;
    let mut archive = Archive {
        sidecar: PathBuf::new(),
        sidecar_plan: None,
        members: Vec::new(),
        memory: Some(bytes),
    };
    archive.flatten(header.files, Path::new(""), start, len, budget, report)?;
    // Whole-ASAR packages have no suffix/padding outside the declared payload.
    let end = archive
        .members
        .iter()
        .filter_map(|m| m.offset.zip(m.size))
        .map(|(offset, size)| offset + size)
        .max()
        .unwrap_or(start);
    if end != len {
        return Err(refusal("trailing bytes after ZPX ASAR payload"));
    }
    plan.archive = Some(archive);
    finish(plan, budget, report)
}

fn finish(plan: Plan, budget: &Budget, report: &mut LegacyEntryReport) -> Result<Plan> {
    let archive = plan
        .archive
        .as_ref()
        .ok_or_else(|| refusal("missing ASAR plan"))?;
    let mut absent = 0;
    for member in &archive.members {
        if let Some(size) = member.size {
            if member.offset.is_none()
                && archive.unpacked_node(&member.relative)?.metadata.len() != size
            {
                return Err(refusal(format!(
                    "sidecar size mismatch: {}",
                    member.relative.display()
                )));
            }
            if member.integrity.is_none() {
                absent += 1;
            }
        }
    }
    if absent > 0 {
        report.risks.push(format!(
            "ASAR integrity absent for {absent} file(s); no authenticated provenance"
        ));
    }
    report.risks.push(
        "Declared ASAR integrity verifies bytes, not trusted provenance or runtime API parity"
            .into(),
    );
    // The destination volume may be case-insensitive: the loader would select
    // any case alias of this reserved root as v2 instead of the reviewed v1.
    if archive.members.iter().any(|m| {
        m.relative
            .to_str()
            .is_some_and(|name| name.eq_ignore_ascii_case("aitools.manifest.json"))
    }) {
        return Err(refusal("ambiguous/unsupported v1/v2 ASAR root"));
    }
    let manifest = archive
        .members
        .iter()
        .find(|m| m.relative == Path::new("plugin.json") && m.size.is_some())
        .ok_or_else(|| refusal("ASAR requires regular plugin.json"))?;
    let manifest_size = manifest
        .size
        .ok_or_else(|| refusal("ASAR requires regular plugin.json"))?;
    if manifest_size > budget.limits.max_manifest_bytes {
        return Err(refusal("manifest byte limit exceeded"));
    }
    let mut bytes = Vec::new();
    for member in &archive.members {
        if member.size.is_some() {
            if member.relative == Path::new("plugin.json") {
                archive.read_member(&plan, member, &mut bytes)?;
            } else {
                archive.read_member(&plan, member, &mut std::io::sink())?;
            }
        }
    }
    validate_manifest(&bytes, &plan, report, &budget.limits)?;
    recheck_plan(&plan)?;
    if report.errors.is_empty() {
        report.manifest_loadable = true;
        report.importable = true;
    }
    Ok(plan)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(root: &Path) -> PathBuf {
        let archive = root.join("source.asar");
        let manifest = br#"{"name":"test","main":"main"}"#;
        let header = serde_json::to_vec(&serde_json::json!({"files": {
            "plugin.json":{"size":manifest.len(),"offset":"0"},
            "main":{"size":4,"unpacked":true}
        }}))
        .unwrap();
        let aligned = (header.len() + 3) & !3;
        let mut bytes = Vec::new();
        bytes.extend(4u32.to_le_bytes());
        bytes.extend(((aligned + 8) as u32).to_le_bytes());
        bytes.extend(((aligned + 4) as u32).to_le_bytes());
        bytes.extend((header.len() as u32).to_le_bytes());
        bytes.extend(header);
        bytes.resize(16 + aligned, 0);
        bytes.extend(manifest);
        fs::write(&archive, bytes).unwrap();
        fs::create_dir(root.join("source.asar.unpacked")).unwrap();
        fs::write(root.join("source.asar.unpacked/main"), b"main").unwrap();
        archive
    }

    #[test]
    fn spec_012_r7_zpx_copy_failure_cleans_only_owned_destination() {
        let tmp = tempfile::tempdir().unwrap();
        let source = tmp.path().join("source.zpx");
        let manifest = br#"{"name":"test","main":"main"}"#;
        let header = serde_json::to_vec(&serde_json::json!({"files": {
            "plugin.json":{"size":manifest.len(),"offset":"0"},
            "main":{"size":4,"offset":manifest.len().to_string()}
        }}))
        .unwrap();
        let aligned = (header.len() + 3) & !3;
        let mut bytes = Vec::new();
        for n in [4, aligned + 8, aligned + 4, header.len()] {
            bytes.extend((n as u32).to_le_bytes());
        }
        bytes.extend(header);
        bytes.resize(16 + aligned, 0);
        bytes.extend(manifest);
        bytes.extend(b"main");
        let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        encoder.write_all(&bytes).unwrap();
        let compressed = encoder.finish().unwrap();
        fs::write(&source, &compressed).unwrap();
        let (report, plan) = inspect_entry(&source, &mut Budget::new(LegacyLimits::default()));
        assert!(report.importable, "{report:?}");
        let mut plan = plan.unwrap();
        let archive = plan.archive.as_mut().unwrap();
        let member = archive
            .members
            .iter()
            .find(|m| m.relative == Path::new("main"))
            .unwrap();
        archive.members.push(Member {
            relative: PathBuf::from("main"),
            size: member.size,
            offset: member.offset,
            executable: false,
            integrity: None,
        });
        let target = tmp.path().join("out");
        assert!(copy_to_new_destination(&plan, &target).is_err());
        assert!(!target.exists());
        fs::create_dir(&target).unwrap();
        fs::write(target.join("keep"), b"keep").unwrap();
        assert!(copy_to_new_destination(&plan, &target).is_err());
        assert_eq!(fs::read(target.join("keep")).unwrap(), b"keep");
        assert_eq!(fs::read(&source).unwrap(), compressed);
    }

    #[test]
    fn spec_012_r5a_copy_failure_cleans_only_owned_destination() {
        let tmp = tempfile::tempdir().unwrap();
        let source = fixture(tmp.path());
        let (report, plan) = inspect_entry(&source, &mut Budget::new(LegacyLimits::default()));
        assert!(report.importable, "{report:?}");
        let mut plan = plan.unwrap();
        let archive = plan.archive.as_mut().unwrap();
        archive.members.push(Member {
            relative: PathBuf::from("main"),
            size: Some(4),
            offset: None,
            executable: false,
            integrity: None,
        });
        let target = tmp.path().join("out");
        assert!(copy_to_new_destination(&plan, &target).is_err());
        assert!(!target.exists());
        fs::create_dir(&target).unwrap();
        fs::write(target.join("sentinel"), b"keep").unwrap();
        assert!(copy_to_new_destination(&plan, &target).is_err());
        assert_eq!(fs::read(target.join("sentinel")).unwrap(), b"keep");
        assert_eq!(
            fs::read(tmp.path().join("source.asar.unpacked/main")).unwrap(),
            b"main"
        );
    }

    #[test]
    fn spec_012_r5a_rechecks_archive_sidecar_files_and_directory_identity() {
        for item in [
            "source.asar",
            "source.asar.unpacked/main",
            "source.asar.unpacked",
        ] {
            let tmp = tempfile::tempdir().unwrap();
            let source = fixture(tmp.path());
            let (report, plan) = inspect_entry(&source, &mut Budget::new(LegacyLimits::default()));
            assert!(report.importable);
            let plan = plan.unwrap();
            let path = tmp.path().join(item);
            let backup = tmp.path().join("backup");
            fs::rename(&path, &backup).unwrap();
            if backup.is_dir() {
                fs::create_dir(&path).unwrap();
            } else {
                fs::copy(&backup, &path).unwrap();
            }
            assert!(recheck_plan(&plan).is_err());
            let output = tmp.path().join("out");
            assert!(copy_to_new_destination(&plan, &output).is_err());
            assert!(!output.exists());
        }
    }
}
