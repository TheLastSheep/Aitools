//! SPEC-012-R5: offline static inspection and unchanged v1 copying.
//!
//! Trust boundary: the source and destination parent must remain stable/offline for the
//! operation. Metadata/handle rechecks catch ordinary changes, not hostile concurrent
//! path replacement. Final-directory creation is exclusive, NOT atomic publication.

use std::collections::BTreeSet;
use std::fs::{self, File, Metadata, OpenOptions};
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};

use aitools_core::{decode_manifest_bytes, load_plugin_dir, PluginManifest};
use serde::Serialize;
use serde_json::Value;

use crate::{CliError, Result};

mod asar;
mod asar_integrity;
mod packages;

#[derive(Clone, Copy, Debug, Serialize)]
pub struct LegacyLimits {
    pub max_depth: usize,
    pub max_entries: usize,
    pub max_total_bytes: u64,
    pub max_manifest_bytes: u64,
    /// Per-entrypoint byte bound for the static frozen-global API usage review.
    pub max_api_scan_bytes: u64,
}

impl Default for LegacyLimits {
    fn default() -> Self {
        Self {
            max_depth: 32,
            max_entries: 10_000,
            max_total_bytes: 256 * 1024 * 1024,
            max_manifest_bytes: 1024 * 1024,
            max_api_scan_bytes: 1024 * 1024,
        }
    }
}

fn warnings() -> Vec<String> {
    [
        "This is static inspection only; manifest loadability does not guarantee runtime API compatibility (including Electron/Node, native addons, account or cloud APIs).",
        "Configuration and user database data are not migrated; no host preferences or user databases are opened. Only the explicitly supplied plugin source is inspected/copied.",
        "Use an offline, stable source and destination parent. Metadata rechecks do not protect against hostile concurrent replacement.",
        "Import does not execute, register, enable or grant permissions. Rescan the destination only after successful completion; this is not atomic publication.",
    ].into_iter().map(str::to_owned).collect()
}

#[derive(Debug, Serialize)]
pub struct LegacyEntryReport {
    pub source: PathBuf,
    pub kind: String,
    pub manifest_loadable: bool,
    pub importable: bool,
    pub plugin_id: Option<String>,
    pub files: usize,
    pub total_bytes: u64,
    pub risks: Vec<String>,
    pub errors: Vec<String>,
    /// Sorted unique frozen globals referenced by the reviewed entrypoints (`SPEC-012-R9`).
    pub api_globals: Vec<String>,
    /// Sorted unique `<global>.<member>` pairs found by the static review (`SPEC-012-R9`).
    pub api_members: Vec<String>,
}

impl LegacyEntryReport {
    fn new(source: &Path, kind: &str) -> Self {
        Self {
            source: source.to_path_buf(),
            kind: kind.to_owned(),
            manifest_loadable: false,
            importable: false,
            plugin_id: None,
            files: 0,
            total_bytes: 0,
            risks: Vec::new(),
            errors: Vec::new(),
            api_globals: Vec::new(),
            api_members: Vec::new(),
        }
    }
}

#[derive(Debug, Serialize)]
pub struct LegacyInspectionReport {
    pub source: PathBuf,
    pub source_kind: String,
    pub entries: Vec<LegacyEntryReport>,
    pub errors: Vec<String>,
    pub warnings: Vec<String>,
    pub limits: LegacyLimits,
    pub runtime_compatibility_verified: bool,
    pub configuration_migrated: bool,
    pub user_data_migrated: bool,
}

#[derive(Debug, Serialize)]
pub struct LegacyImportReport {
    pub source: PathBuf,
    pub destination: PathBuf,
    pub plugin: LegacyEntryReport,
    pub warnings: Vec<String>,
    pub requires_rescan: bool,
    pub registered: bool,
    pub enabled: bool,
    pub executed: bool,
    pub permissions_granted: bool,
    pub runtime_compatibility_verified: bool,
    pub configuration_migrated: bool,
    pub user_data_migrated: bool,
}

struct Node {
    relative: PathBuf,
    metadata: Metadata,
}

struct Plan {
    root: PathBuf,
    root_metadata: Metadata,
    nodes: Vec<Node>,
    archive: Option<asar::Archive>,
    package: Option<packages::Package>,
}

impl Plan {
    fn contains_file(&self, relative: &Path) -> bool {
        if let Some(package) = &self.package {
            return package.contains_file(relative);
        }
        self.archive.as_ref().map_or_else(
            || {
                self.nodes
                    .iter()
                    .any(|n| n.relative == relative && n.metadata.is_file())
            },
            |archive| archive.contains_file(relative),
        )
    }
}

struct Budget {
    limits: LegacyLimits,
    entries: usize,
    bytes: u64,
}

impl Budget {
    fn new(limits: LegacyLimits) -> Self {
        Self {
            limits,
            entries: 0,
            bytes: 0,
        }
    }

    fn entry(&mut self) -> Result<()> {
        if self.entries >= self.limits.max_entries {
            return Err(refusal(
                "entry limit reached; remaining entries were not inspected",
            ));
        }
        self.entries += 1;
        Ok(())
    }

    fn bytes(&mut self, bytes: u64) -> Result<()> {
        if bytes > self.limits.max_total_bytes.saturating_sub(self.bytes) {
            return Err(refusal(
                "total byte limit exceeded; tree inspection is incomplete",
            ));
        }
        self.bytes += bytes;
        Ok(())
    }
}

fn refusal(message: impl Into<String>) -> CliError {
    CliError::AuditFailed(message.into())
}

// Collecting components removes trailing '/.' so a symlink supplied as 'link/.'
// cannot be mistaken for a real root directory. Canonical parents may be aliases
// (e.g. macOS /var); links INSIDE the selected source tree are never accepted.
fn normalized(source: &Path) -> PathBuf {
    source.components().collect()
}

fn kind(path: &Path) -> Result<&'static str> {
    let meta = fs::symlink_metadata(normalized(path))?;
    if meta.file_type().is_symlink() {
        return Ok("symbolic_link");
    }
    if meta.is_dir() {
        return Ok(if asar::sidecar_archive(path).is_some() {
            "asar_sidecar"
        } else {
            "unpacked_directory"
        });
    }
    if !meta.is_file() {
        return Ok("special_file");
    }
    Ok(
        match path
            .extension()
            .and_then(|s| s.to_str())
            .map(str::to_ascii_lowercase)
            .as_deref()
        {
            Some("asar") => "asar",
            Some("zpx") => "zpx",
            Some("zip") => "zip",
            Some("upx") => "unsupported_upx",
            Some("upxs") => "unsupported_upxs",
            Some("atp") => "atp",
            _ => "unknown",
        },
    )
}

fn marker_exists(dir: &Path, name: &str) -> Result<bool> {
    match fs::symlink_metadata(dir.join(name)) {
        Ok(_) => Ok(true),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e.into()),
    }
}

/// Inspect a v1 directory, ASAR/sidecar, zTools ZPX/ZIP, aitools `.atp` pack, or immediate
/// collection members.
/// Package inspection uses bounded memory; ASAR streams bounded data without temporary extraction
/// or execution. Paired sidecars are deduplicated; orphan sidecars remain errors.
/// Unsupported/malformed inputs are report errors, not an early exit hiding siblings.
/// Limits apply across the collection; integrity is not authenticated provenance.
///
/// # Errors
/// Serialization is left to the caller; input failures are retained in the report.
pub fn inspect_legacy(source: &Path) -> Result<LegacyInspectionReport> {
    Ok(inspect_with_limits(source, LegacyLimits::default()))
}

fn inspect_with_limits(source: &Path, limits: LegacyLimits) -> LegacyInspectionReport {
    let mut report = LegacyInspectionReport {
        source: source.to_path_buf(),
        source_kind: "unknown".into(),
        entries: Vec::new(),
        errors: Vec::new(),
        warnings: warnings(),
        limits,
        runtime_compatibility_verified: false,
        configuration_migrated: false,
        user_data_migrated: false,
    };
    let mut budget = Budget::new(limits);
    let collect = (|| -> Result<bool> {
        report.source_kind = kind(source)?.to_owned();
        Ok(report.source_kind == "unpacked_directory"
            && !marker_exists(source, "plugin.json")?
            && !marker_exists(source, "aitools.manifest.json")?)
    })();
    match collect {
        Ok(true) => {
            report.source_kind = "collection".into();
            match fs::read_dir(source) {
                Ok(children) => {
                    // Bound collection enumeration too, even if every member is unknown.
                    for child in children {
                        if let Err(e) = budget.entry() {
                            report.errors.push(e.to_string());
                            break;
                        }
                        match child {
                            Ok(child) => {
                                let path = child.path();
                                // The archive inspection validates its exact sidecar, including
                                // links/special files. Never treat a paired sidecar as a plugin.
                                let paired = asar::sidecar_archive(&path)
                                    .is_some_and(|archive| matches!(kind(&archive), Ok("asar")));
                                if !paired {
                                    report.entries.push(inspect_entry(&path, &mut budget).0);
                                }
                            }
                            Err(e) => report.errors.push(e.to_string()),
                        }
                    }
                }
                Err(e) => report.errors.push(e.to_string()),
            }
        }
        Ok(false) => report.entries.push(inspect_entry(source, &mut budget).0),
        Err(e) => report.errors.push(e.to_string()),
    }
    report.entries.sort_by(|a, b| a.source.cmp(&b.source));
    for entry in &report.entries {
        for error in &entry.errors {
            report
                .errors
                .push(format!("{}: {error}", entry.source.display()));
        }
    }
    report
}

fn inspect_entry(source: &Path, budget: &mut Budget) -> (LegacyEntryReport, Option<Plan>) {
    let mut report = LegacyEntryReport::new(source, "unknown");
    let result = (|| -> Result<Plan> {
        report.kind = kind(source)?.to_owned();
        match report.kind.as_str() {
            "asar" | "asar_sidecar" => return asar::inspect(source, budget, &mut report),
            "zpx" | "zip" | "atp" => return packages::inspect(source, budget, &mut report),
            "unpacked_directory" => (),
            "symbolic_link" => return Err(refusal("source is a symbolic link")),
            "special_file" => return Err(refusal("source is a special file")),
            other => {
                let reason = match other {
                    "unsupported_upx" => "this project currently has no verified format contract or legally reproducible sample for UPX; no container parser is guessed",
                    "unsupported_upxs" => "the official uTools changelog v5.0.0 (https://res.u-tools.cn/update_description/5.0.0/index.html) states that UPXS installation packages include encryption and developer signature information; no ZIP/ASAR container is guessed and no decryption is attempted",
                    _ => "unrecognized input format; no container parser is guessed",
                };
                return Err(refusal(format!(
                    "unsupported input: {other}; {reason}; input is not executed; only v1 directories, paired ASAR, zTools ZPX/ZIP and aitools .atp packs can be imported. To proceed: supply one of those supported inputs"
                )));
            }
        }
        let root = fs::canonicalize(source)?;
        let root_metadata = fs::symlink_metadata(&root)?;
        let v1 = marker_exists(&root, "plugin.json")?;
        let v2 = marker_exists(&root, "aitools.manifest.json")?;
        if v1 && v2 {
            return Err(refusal(
                "ambiguous v1/v2 root: both manifests exist. To proceed: keep exactly one manifest at the plugin root",
            ));
        }
        if !v1 {
            return Err(refusal(
                "unsupported directory: an unpacked v1 plugin.json is required. To proceed: inspect the directory whose root contains plugin.json, or add a root plugin.json to this directory",
            ));
        }
        let mut plan = Plan {
            root,
            root_metadata,
            nodes: Vec::new(),
            archive: None,
            package: None,
        };
        walk(&mut plan, Path::new(""), 0, budget, &mut report)?;
        if !report.errors.is_empty() {
            return Ok(plan);
        }
        let manifest_node = plan
            .nodes
            .iter()
            .find(|n| n.relative == Path::new("plugin.json") && n.metadata.is_file())
            .ok_or_else(|| refusal("plugin.json must be a regular file"))?;
        if manifest_node.metadata.len() > budget.limits.max_manifest_bytes {
            return Err(refusal("manifest byte limit exceeded"));
        }
        let mut manifest_file =
            open_checked(&plan.root.join("plugin.json"), &manifest_node.metadata)?;
        let mut bytes = Vec::new();
        Read::by_ref(&mut manifest_file)
            .take(budget.limits.max_manifest_bytes + 1)
            .read_to_end(&mut bytes)?;
        if bytes.len() as u64 > budget.limits.max_manifest_bytes {
            return Err(refusal("manifest byte limit exceeded"));
        }
        ensure_unchanged(&manifest_node.metadata, &manifest_file.metadata()?)?;
        validate_manifest(&bytes, &plan, &mut report, &budget.limits)?;
        if report.errors.is_empty() {
            // Run the existing loader only after all its file entrypoints are proven local.
            recheck_plan(&plan)?;
            let loaded = load_plugin_dir(&plan.root)?;
            if loaded.v1.is_none() || loaded.v2.is_some() {
                return Err(refusal("source changed: expected v1 manifest"));
            }
            recheck_plan(&plan)?;
            report.manifest_loadable = true;
            report.plugin_id = Some(loaded.id);
            report.importable = true;
        }
        Ok(plan)
    })();
    match result {
        Ok(plan) => (report, Some(plan)),
        Err(e) => {
            report.errors.push(e.to_string());
            (report, None)
        }
    }
}

fn walk(
    plan: &mut Plan,
    relative: &Path,
    depth: usize,
    budget: &mut Budget,
    report: &mut LegacyEntryReport,
) -> Result<()> {
    for child in fs::read_dir(plan.root.join(relative))? {
        budget.entry()?;
        let child = child?;
        let rel = relative.join(child.file_name());
        let path = plan.root.join(&rel);
        let meta = fs::symlink_metadata(&path)?;
        if meta.file_type().is_symlink() {
            report
                .errors
                .push(format!("symbolic link refused: {}", rel.display()));
            continue;
        }
        if !meta.is_file() && !meta.is_dir() {
            report
                .errors
                .push(format!("special file refused: {}", rel.display()));
            continue;
        }
        if depth + 1 > budget.limits.max_depth {
            report.errors.push(format!(
                "depth limit exceeded: {} (subtree not inspected)",
                rel.display()
            ));
            continue;
        }
        if meta.is_file() {
            budget.bytes(meta.len())?;
            report.files += 1;
            report.total_bytes += meta.len();
            if path
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("node"))
            {
                report.risks.push(format!(
                    "native .node addon requires manual review; not executed: {}",
                    rel.display()
                ));
            }
        }
        let is_dir = meta.is_dir();
        plan.nodes.push(Node {
            relative: rel.clone(),
            metadata: meta,
        });
        if is_dir {
            // An unreadable subtree must not hide errors in other siblings.
            if let Err(e) = walk(plan, &rel, depth + 1, budget, report) {
                report.errors.push(format!("{}: {e}", rel.display()));
                if budget.entries >= budget.limits.max_entries {
                    break;
                }
            }
        }
    }
    Ok(())
}

fn validate_manifest(
    bytes: &[u8],
    plan: &Plan,
    report: &mut LegacyEntryReport,
    limits: &LegacyLimits,
) -> Result<()> {
    let raw = decode_manifest_bytes(bytes)?;
    let value: Value = serde_json::from_str(&raw)?;
    let manifest: PluginManifest = match serde_json::from_str(&raw) {
        Ok(manifest) => manifest,
        // SPEC-012-R10: the one hard refusal point for an official-shape uTools 8.0 manifest.
        Err(error) if matches!(value.get("name"), None | Some(Value::Null)) => {
            return Err(refusal(format!(
                "plugin.json has no `name`: this loader derives the plugin id from `name`, and the uTools 8.0 official plugin.json documents no `name`, so add `name` before inspection or import; no name is derived automatically ({error})"
            )));
        }
        Err(error) => {
            let message = error.to_string();
            if message.contains("invalid type") {
                return Err(refusal(format!(
                    "plugin.json has a field of the wrong type ({message}). To proceed: every entrypoint field (main, preload, logo, icon, features[].icon, development.main, development.preload) must be a relative path string"
                )));
            }
            return Err(error.into());
        }
    };
    if manifest.effective_main().is_none() && manifest.effective_preload().is_none() {
        report.errors.push(
            "missing entrypoint: main or preload is required. To proceed: declare `main` (or `development.main`) or `preload` in plugin.json"
                .into(),
        );
    }
    check_entry_fields(&value, "manifest", plan, &mut report.errors);
    if let Some(development) = value.get("development") {
        let mut development = development.clone();
        let root_main_wins = manifest
            .main
            .as_deref()
            .is_some_and(|s| !s.trim().is_empty());
        let inactive_url = development
            .get("main")
            .and_then(Value::as_str)
            .is_some_and(|s| {
                let s = s.trim().to_ascii_lowercase();
                s.starts_with("http://") || s.starts_with("https://")
            });
        if root_main_wins && inactive_url {
            report.risks.push("inactive development.main URL ignored because local root main takes precedence; review before development use".into());
            if let Some(fields) = development.as_object_mut() {
                fields.remove("main");
            }
        }
        check_entry_fields(&development, "development", plan, &mut report.errors);
    }
    if let Some(features) = value.get("features").and_then(Value::as_array) {
        for (index, feature) in features.iter().enumerate() {
            check_entry_fields(
                feature,
                &format!("features[{index}]"),
                plan,
                &mut report.errors,
            );
        }
    }
    if let Some(preload) = manifest.effective_preload() {
        report.risks.push(format!(
            "preload requires manual Node/Electron/API review: {preload}"
        ));
    }
    review_manifest_compatibility(&value, report);
    review_api_usage(plan, &manifest, report, limits);
    report.plugin_id = Some(aitools_core::sanitize_plugin_id(&manifest.name));
    Ok(())
}

/// Resolve a manifest entrypoint to a local relative path, or `None` when it escapes.
fn local_entry(raw: &str) -> Option<PathBuf> {
    let raw = raw.trim();
    let relative = Path::new(raw);
    // Reject URI/Windows/encoded traversal forms as well as native absolute and '..'.
    if raw.contains([':', '\\', '\0', '%', '?', '#'])
        || relative.is_absolute()
        || relative
            .components()
            .any(|c| !matches!(c, Component::Normal(_) | Component::CurDir))
    {
        return None;
    }
    Some(
        relative
            .components()
            .filter(|component| *component != Component::CurDir)
            .collect(),
    )
}

fn check_entry_fields(value: &Value, prefix: &str, plan: &Plan, errors: &mut Vec<String>) {
    for field in ["main", "preload", "logo", "icon", "wasm_entry"] {
        let Some(raw) = value.get(field).filter(|v| !v.is_null()) else {
            continue;
        };
        let Some(raw) = raw.as_str() else {
            errors.push(format!(
                "entrypoint {prefix}.{field} must be a string. To proceed: use a relative path string inside the plugin"
            ));
            continue;
        };
        if raw.trim().is_empty() {
            continue;
        }
        let Some(relative) = local_entry(raw) else {
            errors.push(format!(
                "escaping or non-local entrypoint {prefix}.{field}: {raw}. To proceed: use a relative path inside the plugin without `:`, `\\`, `%`, `?`, `#`, an absolute prefix or `..`"
            ));
            continue;
        };
        if !plan.contains_file(&relative) {
            errors.push(format!(
                "missing/non-file entrypoint {prefix}.{field}: {raw}. To proceed: add that file to the plugin or correct the path"
            ));
        }
    }
}

/// Root manifest keys this loader reads; anything else is reported as ignored (`SPEC-012-R11`).
const KNOWN_MANIFEST_KEYS: [&str; 21] = [
    "$schema",
    "author",
    "description",
    "development",
    "features",
    "height",
    "homepage",
    "logo",
    "main",
    "name",
    "permissions",
    "platform",
    "pluginName",
    "pluginSetting",
    "preload",
    "providers",
    "title",
    "tools",
    "version",
    "wasm_entry",
    "width",
];

/// Maximum ignored key/tool names listed in one advisory before the count carries the rest.
const MAX_ADVISORY_NAMES: usize = 16;

fn join_capped(names: &BTreeSet<&str>) -> String {
    let listed: Vec<&str> = names.iter().take(MAX_ADVISORY_NAMES).copied().collect();
    let mut out = listed.join(", ");
    if names.len() > listed.len() {
        out.push_str(", …");
    }
    out
}

/// Advisory review of manifest fields this loader silently drops or defaults (`SPEC-012-R11`).
/// Never an error or refusal: these are review prompts, not acceptance changes.
fn review_manifest_compatibility(value: &Value, report: &mut LegacyEntryReport) {
    let Some(object) = value.as_object() else {
        return;
    };
    let unknown: BTreeSet<&str> = object
        .keys()
        .map(String::as_str)
        .filter(|key| !KNOWN_MANIFEST_KEYS.contains(key))
        .collect();
    if !unknown.is_empty() {
        report.risks.push(format!(
            "{} root manifest key(s) are ignored by this loader: {}; confirm they are not required before switching hosts",
            unknown.len(),
            join_capped(&unknown)
        ));
    }

    let features = value.get("features").and_then(Value::as_array);
    let described = features.map_or(0, |features| {
        features
            .iter()
            .filter(|feature| {
                feature
                    .get("description")
                    .is_some_and(|description| !description.is_null())
            })
            .count()
    });
    if described > 0 {
        report.risks.push(format!(
            "{described} feature(s) declare `description`, which this loader drops (it reads `explain` and `label`); add `explain` to keep the text"
        ));
    }

    if value
        .get("pluginSetting")
        .and_then(|setting| setting.get("single"))
        .is_none_or(Value::is_null)
    {
        report.risks.push(
            "pluginSetting.single is not declared; this loader defaults it to false while uTools documents true, so declare it explicitly to avoid a window-behaviour difference"
                .into(),
        );
    }

    if let Some(tools) = value.get("tools").and_then(Value::as_object) {
        let missing: BTreeSet<&str> = tools
            .iter()
            .filter(|(_, tool)| tool.get("inputSchema").is_none_or(Value::is_null))
            .map(|(name, _)| name.as_str())
            .collect();
        if !missing.is_empty() {
            report.risks.push(format!(
                "{} tool(s) have no inputSchema, which uTools requires and this loader tolerates: {}",
                missing.len(),
                join_capped(&missing)
            ));
        }
    }

    let has_logo = object.get("logo").is_some_and(|logo| !logo.is_null());
    let has_feature_icon = features.is_some_and(|features| {
        features
            .iter()
            .any(|feature| feature.get("icon").is_some_and(|icon| !icon.is_null()))
    });
    if !has_logo && !has_feature_icon {
        report.risks.push(
            "no root `logo` and no `features[].icon`; this loader falls back to logo.svg, logo.png, icon.svg or icon.png in the plugin root"
                .into(),
        );
    }
}

/// Frozen globals this host aliases in legacy-compat webviews (`SPEC-008-R1`, `SPEC-015-R4`).
const API_GLOBALS: [&str; 4] = ["aitools", "rubick", "utools", "ztools"];

/// Prefixes whose property access still denotes the frozen global itself.
const API_GLOBAL_PREFIXES: [&str; 3] = ["window", "globalThis", "self"];

enum EntryBytes {
    Absent,
    TooLarge,
    Bytes(Vec<u8>),
}

/// Bounded, read-only access to one already-validated local entrypoint.
fn entry_bytes(plan: &Plan, relative: &Path, limit: u64) -> Result<EntryBytes> {
    if !plan.contains_file(relative) {
        return Ok(EntryBytes::Absent);
    }
    if let Some(package) = &plan.package {
        return Ok(match package.member_bytes(relative) {
            Some(bytes) if bytes.len() as u64 > limit => EntryBytes::TooLarge,
            Some(bytes) => EntryBytes::Bytes(bytes.to_vec()),
            None => EntryBytes::Absent,
        });
    }
    if let Some(archive) = &plan.archive {
        return match archive.member_size(relative) {
            None => Ok(EntryBytes::Absent),
            Some(size) if size > limit => Ok(EntryBytes::TooLarge),
            Some(_) => Ok(match archive.member_bytes(plan, relative)? {
                Some(bytes) => EntryBytes::Bytes(bytes),
                None => EntryBytes::Absent,
            }),
        };
    }
    let node = plan
        .nodes
        .iter()
        .find(|n| n.relative == relative && n.metadata.is_file())
        .ok_or_else(|| refusal("entrypoint is not a regular file"))?;
    if node.metadata.len() > limit {
        return Ok(EntryBytes::TooLarge);
    }
    let mut file = open_checked(&plan.root.join(relative), &node.metadata)?;
    let mut bytes = Vec::new();
    Read::by_ref(&mut file)
        .take(limit.saturating_add(1))
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > limit {
        return Ok(EntryBytes::TooLarge);
    }
    ensure_unchanged(&node.metadata, &file.metadata()?)?;
    Ok(EntryBytes::Bytes(bytes))
}

fn identifier_char(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'$')
}

/// Textual `global.member` scan. Destructuring, aliasing and dynamic access are not detected.
fn scan_api_usage(text: &str, globals: &mut BTreeSet<String>, members: &mut BTreeSet<String>) {
    let bytes = text.as_bytes();
    for global in API_GLOBALS {
        let needle = global.as_bytes();
        let mut start = 0;
        while let Some(found) = text[start..].find(global) {
            let at = start + found;
            start = at + needle.len();
            if at + needle.len() >= bytes.len() || bytes[at + needle.len()] != b'.' {
                continue;
            }
            let member_start = at + needle.len() + 1;
            if member_start >= bytes.len() || !identifier_char(bytes[member_start]) {
                continue;
            }
            let mut end = member_start;
            while end < bytes.len() && identifier_char(bytes[end]) {
                end += 1;
            }
            if !global_prefix_allowed(text, at) {
                continue;
            }
            globals.insert(global.to_owned());
            members.insert(format!("{global}.{}", &text[member_start..end]));
        }
    }
}

/// Accept a bare global, or one reached through `window.` / `globalThis.` / `self.`.
fn global_prefix_allowed(text: &str, at: usize) -> bool {
    if at == 0 {
        return true;
    }
    let before = text.as_bytes()[at - 1];
    if identifier_char(before) {
        return false;
    }
    if before != b'.' {
        return true;
    }
    let head = &text[..at - 1];
    API_GLOBAL_PREFIXES.iter().any(|prefix| {
        head.ends_with(prefix)
            && head.len() >= prefix.len()
            && (head.len() == prefix.len()
                || !identifier_char(head.as_bytes()[head.len() - prefix.len() - 1]))
    })
}

/// Advisory static review of frozen-global API usage; never executes plugin code.
fn review_api_usage(
    plan: &Plan,
    manifest: &PluginManifest,
    report: &mut LegacyEntryReport,
    limits: &LegacyLimits,
) {
    let mut globals = BTreeSet::new();
    let mut members = BTreeSet::new();
    for (field, raw) in [
        ("main", manifest.effective_main()),
        ("preload", manifest.effective_preload()),
    ] {
        let Some(raw) = raw else { continue };
        let Some(relative) = local_entry(raw) else {
            continue;
        };
        let outcome = match entry_bytes(plan, &relative, limits.max_api_scan_bytes) {
            Ok(outcome) => outcome,
            Err(error) => {
                report.risks.push(format!(
                    "API usage not scanned for {field} ({}): {error}",
                    relative.display()
                ));
                continue;
            }
        };
        match outcome {
            EntryBytes::Absent => {}
            EntryBytes::TooLarge => report.risks.push(format!(
                "API usage not scanned for {field} ({}): exceeds the {} byte scan limit",
                relative.display(),
                limits.max_api_scan_bytes
            )),
            EntryBytes::Bytes(bytes) => match std::str::from_utf8(&bytes) {
                Ok(text) => scan_api_usage(text, &mut globals, &mut members),
                Err(_) => report.risks.push(format!(
                    "API usage not scanned for {field} ({}): not UTF-8 text",
                    relative.display()
                )),
            },
        }
    }
    if globals.is_empty() {
        return;
    }
    report.risks.push(format!(
        "static API scan only (no execution): {} global(s), {} member(s); destructuring, aliasing and dynamic access are not detected and no runtime parity is verified",
        globals.len(),
        members.len()
    ));
    report.api_globals = globals.into_iter().collect();
    report.api_members = members.into_iter().collect();
}

fn same_identity(expected: &Metadata, actual: &Metadata) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        expected.dev() == actual.dev() && expected.ino() == actual.ino()
    }
    #[cfg(not(unix))]
    {
        expected.file_type() == actual.file_type()
            && expected.created().ok() == actual.created().ok()
    }
}

fn ensure_unchanged(expected: &Metadata, actual: &Metadata) -> Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if expected.mode() != actual.mode()
            || expected.ctime() != actual.ctime()
            || expected.ctime_nsec() != actual.ctime_nsec()
        {
            return Err(refusal(
                "source changed since inspection (mode/change time)",
            ));
        }
    }
    if !same_identity(expected, actual)
        || expected.file_type() != actual.file_type()
        || expected.len() != actual.len()
        || expected.modified().ok() != actual.modified().ok()
    {
        return Err(refusal(
            "source changed since inspection; retry with an offline stable source",
        ));
    }
    Ok(())
}

fn open_checked(path: &Path, expected: &Metadata) -> Result<File> {
    ensure_unchanged(expected, &fs::symlink_metadata(path)?)?;
    let file = File::open(path)?;
    ensure_unchanged(expected, &file.metadata()?)?;
    Ok(file)
}

fn recheck_plan(plan: &Plan) -> Result<()> {
    ensure_unchanged(&plan.root_metadata, &fs::symlink_metadata(&plan.root)?)?;
    if let Some(archive) = &plan.archive {
        archive.recheck()?;
    }
    for node in &plan.nodes {
        ensure_unchanged(
            &node.metadata,
            &fs::symlink_metadata(plan.root.join(&node.relative))?,
        )?;
    }
    Ok(())
}

/// Materialize a validated v1 directory, ASAR or zTools package without conversion or registration.
/// Bytes and safe executable intent are preserved, never privileged mode bits.
/// The output parent must exist. Only the exclusively created output is cleaned up
/// on failure. Consumers must wait for success before rescanning the destination.
///
/// # Errors
/// Returns `CliError` for unsafe/unsupported input, limits, overlap, existing output,
/// source changes or I/O failures. Never overwrites or cleans up pre-existing output.
pub fn import_legacy(source: &Path, output: &Path) -> Result<LegacyImportReport> {
    let mut budget = Budget::new(LegacyLimits::default());
    let (report, plan) = inspect_entry(source, &mut budget);
    if !report.importable {
        return Err(refusal(report.errors.join("; ")));
    }
    let plan = plan.ok_or_else(|| refusal("inspection produced no copy plan"))?;
    let destination = destination(&plan.root, output)?;
    if let Some(archive) = &plan.archive {
        // Reserve even an absent sidecar; importing there would mutate the artifact.
        if archive.has_external_backing()
            && (destination.starts_with(&archive.sidecar)
                || archive.sidecar.starts_with(&destination))
        {
            return Err(refusal("destination overlaps ASAR sidecar source"));
        }
    }
    recheck_plan(&plan)?;
    copy_to_new_destination(&plan, &destination)?;
    Ok(LegacyImportReport {
        source: plan.root,
        destination,
        plugin: report,
        warnings: warnings(),
        requires_rescan: true,
        registered: false,
        enabled: false,
        executed: false,
        permissions_granted: false,
        runtime_compatibility_verified: false,
        configuration_migrated: false,
        user_data_migrated: false,
    })
}

fn destination(source: &Path, output: &Path) -> Result<PathBuf> {
    if !matches!(output.components().next_back(), Some(Component::Normal(_))) {
        return Err(refusal("destination must name a new directory"));
    }
    let name = output
        .file_name()
        .ok_or_else(|| refusal("destination must name a new directory"))?;
    let parent = output
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let parent = fs::canonicalize(parent)
        .map_err(|e| refusal(format!("destination parent must exist: {e}")))?;
    if !parent.is_dir() {
        return Err(refusal("destination parent must be a directory"));
    }
    let target = parent.join(name);
    if target.starts_with(source) || source.starts_with(&target) {
        return Err(refusal("destination overlaps source"));
    }
    // Exclusive create_dir below is the authority, not this diagnostic precheck.
    match fs::symlink_metadata(&target) {
        Ok(_) => {
            return Err(refusal(
                "destination already exists; refusing overwrite. To proceed: choose a new destination directory name; existing directories are never overwritten",
            ))
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
        Err(e) => return Err(e.into()),
    }
    Ok(target)
}

fn copy_to_new_destination(plan: &Plan, target: &Path) -> Result<()> {
    fs::create_dir(target)?; // Never create parents; failure here must never trigger cleanup.
    let owned = fs::symlink_metadata(target)?;
    let result = copy_plan(plan, target);
    if let Err(error) = result {
        match fs::symlink_metadata(target) {
            Ok(current) if current.is_dir() && same_identity(&owned, &current) => {
                if let Err(cleanup) = fs::remove_dir_all(target) {
                    return Err(refusal(format!(
                        "{error}; cleanup of owned destination failed: {cleanup}"
                    )));
                }
            }
            _ => {
                return Err(refusal(format!(
                    "{error}; destination ownership changed; not cleaned up"
                )))
            }
        }
        return Err(error);
    }
    Ok(())
}

fn copy_plan(plan: &Plan, target: &Path) -> Result<()> {
    if let Some(package) = &plan.package {
        return package.copy(plan, target);
    }
    if let Some(archive) = &plan.archive {
        return archive.copy(plan, target);
    }
    recheck_plan(plan)?;
    for node in &plan.nodes {
        let source = plan.root.join(&node.relative);
        let output = target.join(&node.relative);
        ensure_unchanged(&node.metadata, &fs::symlink_metadata(&source)?)?;
        if node.metadata.is_dir() {
            fs::create_dir(output)?;
            continue;
        }
        let mut input = open_checked(&source, &node.metadata)?;
        let mut output = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(output)?;
        let expected = node.metadata.len();
        let copied = std::io::copy(&mut Read::by_ref(&mut input).take(expected), &mut output)?;
        let mut extra = [0];
        if copied != expected || input.read(&mut extra)? != 0 {
            return Err(refusal("source size changed while copying"));
        }
        ensure_unchanged(&node.metadata, &input.metadata()?)?;
        ensure_unchanged(&node.metadata, &fs::symlink_metadata(&source)?)?;
        output.flush()?;
        set_safe_permissions(&output, executable(&node.metadata))?;
    }
    recheck_plan(plan)
}

fn executable(metadata: &Metadata) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        metadata.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        let _ = metadata;
        false
    }
}

fn set_safe_permissions(file: &File, executable: bool) -> Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        file.set_permissions(fs::Permissions::from_mode(if executable {
            0o755
        } else {
            0o644
        }))?;
    }
    #[cfg(not(unix))]
    {
        let _ = (file, executable);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(parent: &Path, name: &str) -> PathBuf {
        let source = parent.join(name);
        fs::create_dir(&source).unwrap();
        fs::write(
            source.join("plugin.json"),
            br#"{"name":"sample","main":"index.html"}"#,
        )
        .unwrap();
        fs::write(source.join("index.html"), b"original content").unwrap();
        source
    }

    #[test]
    fn spec_012_r5_bounds_tree_and_collection_entry_counts() {
        let tmp = tempfile::tempdir().unwrap();
        let source = fixture(tmp.path(), "source");
        let limits = LegacyLimits {
            max_entries: 1,
            ..LegacyLimits::default()
        };
        let report = inspect_with_limits(&source, limits);
        assert!(!report.entries[0].importable);
        assert!(report.errors.join(";").contains("entry limit"));
        let collection = tmp.path().join("collection");
        fs::create_dir(&collection).unwrap();
        for name in ["a.asar", "b.upx", "c.atp"] {
            fs::write(collection.join(name), b"opaque").unwrap();
        }
        let report = inspect_with_limits(&collection, limits);
        assert_eq!(report.entries.len(), 1);
        assert!(report
            .errors
            .join(";")
            .contains("remaining entries were not inspected"));
    }

    #[test]
    fn spec_012_r5_bounds_aggregate_collection_bytes_and_manifest_size() {
        let tmp = tempfile::tempdir().unwrap();
        let a = fixture(tmp.path(), "a");
        fixture(tmp.path(), "b");
        let limits = LegacyLimits {
            max_total_bytes: 70,
            ..LegacyLimits::default()
        };
        assert!(inspect_with_limits(&a, limits).entries[0].importable);
        let report = inspect_with_limits(tmp.path(), limits);
        assert_eq!(report.entries.len(), 2);
        assert_eq!(report.entries.iter().filter(|e| e.importable).count(), 1);
        assert!(report.errors.join(";").contains("byte limit"));
        let limits = LegacyLimits {
            max_manifest_bytes: 8,
            ..LegacyLimits::default()
        };
        let report = inspect_with_limits(&a, limits);
        assert!(!report.entries[0].importable);
        assert!(report.errors.join(";").contains("manifest byte limit"));
    }

    #[test]
    fn spec_012_r5_copy_failure_cleans_only_its_own_partial_destination() {
        let tmp = tempfile::tempdir().unwrap();
        let source = fixture(tmp.path(), "source");
        let (report, plan) = inspect_entry(&source, &mut Budget::new(LegacyLimits::default()));
        assert!(report.importable);
        let mut plan = plan.unwrap();
        // Deterministic I/O fault: after all original files are copied, duplicate an
        // entry so create_new fails. No race, permissions assumption or live files.
        plan.nodes.push(Node {
            relative: PathBuf::from("index.html"),
            metadata: fs::symlink_metadata(source.join("index.html")).unwrap(),
        });
        let target = tmp.path().join("partial");
        let sentinel = tmp.path().join("sentinel");
        fs::create_dir(&sentinel).unwrap();
        fs::write(sentinel.join("keep"), b"keep").unwrap();
        assert!(copy_to_new_destination(&plan, &target).is_err());
        assert!(!target.exists());
        assert!(copy_to_new_destination(&plan, &sentinel).is_err());
        assert_eq!(fs::read(sentinel.join("keep")).unwrap(), b"keep");
        assert_eq!(
            fs::read(source.join("index.html")).unwrap(),
            b"original content"
        );
    }

    #[test]
    fn spec_012_r5_rechecks_source_metadata_and_open_file_identity() {
        let tmp = tempfile::tempdir().unwrap();
        let source = fixture(tmp.path(), "source");
        let (report, plan) = inspect_entry(&source, &mut Budget::new(LegacyLimits::default()));
        assert!(report.importable);
        let plan = plan.unwrap();
        let path = source.join("index.html");
        let metadata = fs::symlink_metadata(&path).unwrap();
        let replacement = tmp.path().join("replacement");
        fs::write(&replacement, b"modified content").unwrap();
        fs::rename(replacement, &path).unwrap();
        assert!(open_checked(&path, &metadata).is_err());
        assert!(recheck_plan(&plan).is_err());
        let target = tmp.path().join("partial");
        assert!(copy_to_new_destination(&plan, &target).is_err());
        assert!(!target.exists());
    }
}
