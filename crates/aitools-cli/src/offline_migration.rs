//! Explicit, non-destructive offline migration rehearsal (`SPEC-012-R6`).
//!
//! Inputs are curated JSON, never live profiles. Only newly created generation databases
//! are opened. Preview/integrity checks read files without opening LMDB. Checksums detect
//! accidental/external edits, not authenticated provenance or hostile filesystem races.
//! The caller must review free-form values and opaque attachments before declaring them
//! non-sensitive. Source and destination parents must remain offline and stable.

mod contract;
mod filesystem;
mod generation;
mod merge;
pub(crate) mod strict_json;
mod ztools;

use std::{fs, path::Path};

use serde::Serialize;

use crate::{CliError, Result};
use contract::{Bundle, Snapshot};
use filesystem::{new_path, read_json, regular_path, write_new, Lock};
use generation::{load_sandbox, publish, State};

pub use contract::Counts;
pub use ztools::{export_ztools, ZtoolsExportReport};

const REVIEW: &str = "Caller must first review free-form values and opaque attachments; non_sensitive is a declaration, not secret detection. SHA-256 is not a signature. Theme is only a sandbox localStorage mapping, not an applied live host setting. Value-identical documents retain their first source_rev provenance.";

/// Value-free export summary. The digest covers canonical JSON; it is not proof of provenance.
#[derive(Debug, Serialize)]
pub struct ExportReport {
    pub version: u32,
    pub payload_sha256: String,
    pub payload_bytes: usize,
    pub counts: Counts,
    pub review_required: &'static str,
}

/// Read-only comparison; `fingerprint` binds payload, canonical target and current generation.
#[derive(Debug, Serialize)]
pub struct PreviewReport {
    pub version: u32,
    pub fingerprint: String,
    pub current_generation: String,
    pub previous_generation: Option<String>,
    pub counts: Counts,
    pub additions: Counts,
    pub identical: Counts,
    pub conflicts: Counts,
    pub review_required: &'static str,
}

/// Sandbox pointer status; previous generations remain on disk as immutable backups.
#[derive(Debug, Serialize)]
pub struct SandboxReport {
    pub version: u32,
    pub current_generation: String,
    pub previous_generation: Option<String>,
    pub counts: Counts,
    pub changed: bool,
    pub review_required: &'static str,
}

fn invalid(reason: &str) -> CliError {
    CliError::AuditFailed(format!("offline migration: {reason}"))
}

/// Exports a reviewed version-1 logical snapshot to an exclusively created bundle file.
///
/// `value` must be an object of document fields, without top-level `_id` / `_rev`.
/// `source_rev` is optional provenance, never a target concurrency token. Objects have
/// no unknown/duplicate fields; IDs and nested keys are conservatively ASCII-screened.
/// Plugin IDs are 1–128 bytes (`[A-Za-z0-9][A-Za-z0-9_-]*`); record IDs additionally
/// permit `.` and `:` but not `..`. Omit optional theme/source_rev rather than using null.
/// Inputs, bundles and merged states are bounded to 16 MiB / 1000 documents / 1000
/// attachments / 1000 plugin mappings. Canonical payload bytes are compact UTF-8 JSON
/// with recursively sorted object keys and unchanged array order.
///
/// # Errors
/// Refuses malformed, sensitive-looking, oversized or overlapping inputs and existing
/// outputs. Errors never include JSON values, IDs or source parser diagnostics.
pub fn export_snapshot(source: &Path, output: &Path) -> Result<ExportReport> {
    let source = regular_path(source, false)?;
    let output = new_path(output)?;
    filesystem::disjoint(&source, &output)?;
    let payload: Snapshot = read_json(&source)?;
    write_payload(payload, &output)
}

// Both input adapters validate through Bundle::new before publishing an exclusive output.
fn write_payload(payload: Snapshot, output: &Path) -> Result<ExportReport> {
    let bundle = Bundle::new(payload)?;
    let bytes = contract::encode(&bundle)?;
    contract::check_size(bytes.len())?;
    write_new(output, &bytes)?;
    Ok(ExportReport {
        version: 1,
        payload_sha256: bundle.payload_sha256,
        payload_bytes: bundle.payload_bytes,
        counts: bundle.counts,
        review_required: REVIEW,
    })
}

/// Exclusively creates a marked rehearsal directory with an empty, sealed generation.
/// Existing directories (including empty ones) are never adopted.
///
/// # Errors
/// Refuses an existing/unsafe destination or any generation preparation/readback failure.
pub fn init_sandbox(output: &Path) -> Result<SandboxReport> {
    let root = new_path(output)?;
    fs::create_dir(&root)?;
    let result = (|| {
        write_new(&root.join(generation::MARKER), generation::MARKER_BYTES)?;
        fs::create_dir(root.join("generations"))?;
        let _lock = Lock::acquire(&root)?;
        let state = State::empty();
        let id = publish(&root, &state, None)?;
        Ok(SandboxReport {
            version: 1,
            current_generation: id,
            previous_generation: None,
            counts: state.counts(),
            changed: true,
            review_required: REVIEW,
        })
    })();
    if result.is_err() {
        // The directory was exclusively created above; no pre-existing output is removed.
        let _ = fs::remove_dir_all(&root);
    }
    result
}

fn prepare(bundle: &Path, sandbox: &Path, locked: bool) -> Result<(PreviewReport, State)> {
    let bundle = regular_path(bundle, false)?;
    let sandbox = regular_path(sandbox, true)?;
    filesystem::disjoint(&bundle, &sandbox)?;
    let bundle: Bundle = read_json(&bundle)?;
    bundle.validate()?;
    let loaded = load_sandbox(&sandbox, locked)?;
    let (merged, additions, identical, conflicts) = merge::merge(&loaded.state, &bundle.payload)?;
    let fingerprint = contract::digest(&contract::encode(&serde_json::json!({
        "version": 1,
        "bundle": bundle,
        "canonical_target": sandbox.to_str().ok_or_else(|| invalid("target path must be UTF-8"))?,
        "current_generation": loaded.current_generation,
    }))?);
    Ok((
        PreviewReport {
            version: 1,
            fingerprint,
            current_generation: loaded.current_generation,
            previous_generation: loaded.previous_generation,
            counts: bundle.counts,
            additions,
            identical,
            conflicts,
            review_required: REVIEW,
        },
        merged,
    ))
}

/// Validates a bundle and sealed sandbox, comparing only logical state and file hashes.
/// Never opens an existing database, creates a lock, or modifies any file.
///
/// # Errors
/// Refuses invalid bundles, active writers, unmarked/modified/unsafe sandboxes and overlap.
/// Unequal records return counted conflicts (without record values), not an overwrite plan.
pub fn preview_bundle(bundle: &Path, sandbox: &Path) -> Result<PreviewReport> {
    Ok(prepare(bundle, sandbox, false)?.0)
}

/// Applies an unchanged preview under an exclusive writer lock, preserving its predecessor.
/// Creates and reads back a fresh core DB, seals it after close, then replaces `CURRENT`.
/// Identical imports are no-ops. No existing generation database is opened or rewritten.
///
/// # Errors
/// Refuses stale/foreign fingerprints, conflicts, unsafe paths, lock/integrity failures or
/// preparation failures. Any failure before publication leaves the active pointer intact.
pub fn apply_bundle(bundle: &Path, sandbox: &Path, expected: &str) -> Result<SandboxReport> {
    // Validate before creating even a lock in the caller's directory.
    let (before, _) = prepare(bundle, sandbox, false)?;
    if before.fingerprint != expected {
        return Err(invalid("stale preview or wrong target"));
    }
    let root = regular_path(sandbox, true)?;
    let _lock = Lock::acquire(&root)?;
    let (preview, merged) = prepare(bundle, &root, true)?;
    if preview.fingerprint != expected {
        return Err(invalid("stale preview or wrong target"));
    }
    if !preview.conflicts.is_empty() {
        return Err(invalid(
            "conflicts require a newly curated snapshot; overwriting is refused",
        ));
    }
    let changed = !preview.additions.is_empty();
    let (current_generation, previous_generation) = if changed {
        let id = publish(&root, &merged, Some(&preview.current_generation))?;
        (id, Some(preview.current_generation))
    } else {
        (preview.current_generation, preview.previous_generation)
    };
    Ok(SandboxReport {
        version: 1,
        current_generation,
        previous_generation,
        counts: merged.counts(),
        changed,
        review_required: REVIEW,
    })
}

/// Restores the recorded predecessor after validating current and backup file integrity.
/// Retains all generations, including the generation being rolled back.
///
/// # Errors
/// Refuses a mismatched current generation, absent predecessor, concurrent writer or any
/// externally modified JSON/settings/database bytes, rather than discarding later edits.
pub fn rollback_sandbox(sandbox: &Path, expected: &str) -> Result<SandboxReport> {
    let root = regular_path(sandbox, true)?;
    let before = load_sandbox(&root, false)?;
    if before.current_generation != expected {
        return Err(invalid("stale current generation"));
    }
    let _lock = Lock::acquire(&root)?;
    let loaded = load_sandbox(&root, true)?;
    if loaded.current_generation != expected {
        return Err(invalid("stale current generation"));
    }
    let previous = loaded
        .previous_generation
        .ok_or_else(|| invalid("no previous generation"))?;
    let backup = generation::verify_generation(&root.join("generations"), &previous)?;
    generation::switch_current(&root, &previous)?;
    Ok(SandboxReport {
        version: 1,
        current_generation: previous,
        previous_generation: backup.previous_generation,
        counts: backup.state.counts(),
        changed: true,
        review_required: REVIEW,
    })
}
