//! Self-contained zTools packages and aitools `.atp` packs. All preflight decompression
//! stays in memory.
use std::collections::BTreeMap;

use super::*;

#[path = "package_atp.rs"]
mod atp;
#[path = "package_compression.rs"]
mod compression;
#[path = "package_zip.rs"]
mod zip;

const MAX_INPUT: u64 = 64 * 1024 * 1024;
const MAX_ASAR: u64 = 264 * 1024 * 1024 + 8;

#[cfg(test)]
#[path = "package_tests.rs"]
mod tests;

struct Member {
    relative: PathBuf,
    bytes: Option<Vec<u8>>,
    executable: bool,
}

/// Validated in-memory ZIP members, including explicit and implicit directories.
pub(super) struct Package {
    members: Vec<Member>,
}

impl Package {
    /// Resolve a manifest entrypoint against validated ordinary members only.
    pub(super) fn contains_file(&self, path: &Path) -> bool {
        self.members
            .iter()
            .any(|m| m.relative == path && m.bytes.is_some())
    }
    /// Already-validated in-memory bytes for a static review; no additional I/O.
    pub(super) fn member_bytes(&self, path: &Path) -> Option<&[u8]> {
        self.members
            .iter()
            .find(|m| m.relative == path)
            .and_then(|m| m.bytes.as_deref())
    }
    /// Copy into the caller's exclusively owned output, rechecking the source.
    pub(super) fn copy(&self, plan: &Plan, target: &Path) -> Result<()> {
        recheck_plan(plan)?;
        for member in &self.members {
            let path = target.join(&member.relative);
            if let Some(bytes) = &member.bytes {
                let mut file = OpenOptions::new().write(true).create_new(true).open(path)?;
                file.write_all(bytes)?;
                file.flush()?;
                set_safe_permissions(&file, member.executable)?;
            } else {
                fs::create_dir(path)?;
            }
        }
        recheck_plan(plan)
    }
}

/// Read and validate one self-contained package without any filesystem writes.
pub(super) fn inspect(
    source: &Path,
    budget: &mut Budget,
    report: &mut LegacyEntryReport,
) -> Result<Plan> {
    let selected = normalized(source);
    let parent = fs::canonicalize(
        selected
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new(".")),
    )?;
    let root = parent.join(
        selected
            .file_name()
            .ok_or_else(|| refusal("package filename required"))?,
    );
    let root_metadata = fs::symlink_metadata(&root)?;
    if !root_metadata.is_file() || root_metadata.file_type().is_symlink() {
        return Err(refusal("package must be a regular file"));
    }
    if root_metadata.len() > MAX_INPUT {
        return Err(refusal("compressed input byte limit exceeded (64 MiB)"));
    }
    let mut file = open_checked(&root, &root_metadata)?;
    let bytes = compression::bounded_read(&mut file, MAX_INPUT)?;
    if bytes.len() as u64 != root_metadata.len() {
        return Err(refusal("package size changed while reading"));
    }
    ensure_unchanged(&root_metadata, &file.metadata()?)?;
    ensure_unchanged(&root_metadata, &fs::symlink_metadata(&root)?)?;
    let mut plan = Plan {
        root,
        root_metadata,
        nodes: Vec::new(),
        archive: None,
        package: None,
    };
    report.risks.push("Package integrity is not authenticated provenance; manifest.unpack is not executed and native files require manual review".into());
    if report.kind == "zpx" {
        let decompressed = compression::zpx(&bytes, MAX_ASAR)?;
        return asar::inspect_memory(plan, decompressed, budget, report);
    }
    let package = zip::inspect(&bytes, budget, report)?;
    // `.atp` is this repository's own pack format: verify its declared file set and
    // per-file digests before any manifest handling, without claiming authenticity.
    let pack = if report.kind == "atp" {
        Some(atp::verify(
            &package,
            budget.limits.max_manifest_bytes,
            report,
        )?)
    } else {
        None
    };
    let manifest = package
        .members
        .iter()
        .find(|m| m.relative == Path::new("plugin.json"))
        .and_then(|m| m.bytes.as_ref())
        .ok_or_else(|| refusal("ZIP requires root regular plugin.json"))?;
    let manifest = manifest.clone();
    plan.package = Some(package);
    validate_manifest(&manifest, &plan, report, &budget.limits)?;
    if let Some(pack) = &pack {
        if report.plugin_id.as_deref() != Some(pack.plugin_id.as_str()) {
            return Err(refusal(format!(
                "pack pluginId {:?} does not match the plugin.json id {:?}",
                pack.plugin_id, report.plugin_id
            )));
        }
    }
    recheck_plan(&plan)?;
    if report.errors.is_empty() {
        report.importable = true;
        report.manifest_loadable = true;
    }
    Ok(plan)
}

// Registers explicit and implicit directories in a single portable namespace.
// A later explicit directory may complete an implicit parent, but not redefine it.
struct Paths(BTreeMap<String, (String, bool, bool)>);
impl Paths {
    fn insert(&mut self, raw: &str, directory: bool, budget: &mut Budget) -> Result<PathBuf> {
        let raw = if directory {
            raw.strip_suffix('/').unwrap_or(raw)
        } else {
            raw
        };
        let parts: Vec<_> = raw.split('/').collect();
        if parts.len() > budget.limits.max_depth {
            return Err(refusal("ZIP depth limit exceeded"));
        }
        let mut path = String::new();
        for (index, part) in parts.iter().enumerate() {
            asar::safe_component(part)?;
            if index > 0 {
                path.push('/');
            }
            path.push_str(part);
            if index == 0 && part.eq_ignore_ascii_case("aitools.manifest.json") {
                return Err(refusal("ambiguous/unsupported v1/v2 ZIP root"));
            }
            let last = index + 1 == parts.len();
            let dir = !last || directory;
            let key = path.to_ascii_lowercase();
            if let Some((original, is_dir, explicit)) = self.0.get_mut(&key) {
                if original != &path || !*is_dir || !dir || (last && *explicit) {
                    return Err(refusal(
                        "duplicate/colliding ZIP path or file/parent conflict",
                    ));
                }
                *explicit |= last;
            } else {
                budget.entry()?;
                self.0.insert(key, (path.clone(), dir, last));
            }
        }
        Ok(PathBuf::from(raw))
    }
    fn directories(&self) -> Vec<Member> {
        self.0
            .values()
            .filter(|(_, directory, _)| *directory)
            .map(|(path, _, _)| Member {
                relative: PathBuf::from(path),
                bytes: None,
                executable: false,
            })
            .collect()
    }
}
