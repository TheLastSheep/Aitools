//! Plugin delivery targets and mobile companion entry validation (`SPEC-003-R4`, `SPEC-018-R3`).
//!
//! The mobile host (TBox) never downloads or executes plugin code, so `mobile_entry` is a
//! reference to a host-compiled tool id, never a path, URL, script, or Wasm module.

use std::collections::HashSet;

use serde::{Deserialize, Serialize};

use crate::{AitoolsError, ManifestV2, Result};

/// Prefix every mobile tool id must carry (`SPEC-003-R4`).
pub const MOBILE_TOOL_ID_PREFIX: &str = "app.tbox.";

/// Maximum byte length of the slug after [`MOBILE_TOOL_ID_PREFIX`] (`SPEC-003-R4`).
pub const MAX_MOBILE_TOOL_SLUG_BYTES: usize = 64;

/// Surface a v2 plugin can be delivered to (`SPEC-003-R4`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PluginTarget {
    /// The `aitools` desktop workbench.
    Desktop,
    /// The TBox mobile companion (host-compiled tools only).
    Mobile,
}

/// Default delivery targets when a manifest omits `targets`: desktop only (`SPEC-003-R4`).
#[must_use]
pub fn default_targets() -> Vec<PluginTarget> {
    vec![PluginTarget::Desktop]
}

/// Validates a declared `targets` list together with an optional `mobile_entry` (`SPEC-003-R4`).
///
/// # Errors
///
/// Returns [`AitoolsError::Manifest`] if `targets` is empty or has duplicates, if `mobile`
/// is targeted without a valid `mobile_entry`, or if `mobile_entry` is set without `mobile`.
pub fn validate_targets(targets: &[PluginTarget], mobile_entry: Option<&str>) -> Result<()> {
    if targets.is_empty() {
        return Err(AitoolsError::Manifest("targets must not be empty".into()));
    }
    let mut seen = HashSet::with_capacity(targets.len());
    for target in targets {
        if !seen.insert(*target) {
            return Err(AitoolsError::Manifest(format!(
                "targets must not contain duplicates: {target:?}"
            )));
        }
    }
    match (seen.contains(&PluginTarget::Mobile), mobile_entry) {
        (true, Some(entry)) => validate_mobile_tool_id(entry),
        (true, None) => Err(AitoolsError::Manifest(
            "mobile target requires a mobile_entry".into(),
        )),
        (false, Some(_)) => Err(AitoolsError::Manifest(
            "mobile_entry requires \"mobile\" in targets".into(),
        )),
        (false, None) => Ok(()),
    }
}

/// Validates that `id` is a host-compiled mobile tool id `app.tbox.<slug>` (`SPEC-003-R4`).
///
/// `<slug>` is one or more `[a-z0-9]` segments joined by single `-`, at most
/// [`MAX_MOBILE_TOOL_SLUG_BYTES`] bytes.
///
/// # Errors
///
/// Returns [`AitoolsError::Manifest`] if `id` lacks the prefix or the slug is malformed.
pub fn validate_mobile_tool_id(id: &str) -> Result<()> {
    let Some(slug) = id.strip_prefix(MOBILE_TOOL_ID_PREFIX) else {
        return Err(AitoolsError::Manifest(format!(
            "mobile_entry must start with '{MOBILE_TOOL_ID_PREFIX}'"
        )));
    };
    if slug.is_empty() || slug.len() > MAX_MOBILE_TOOL_SLUG_BYTES {
        return Err(AitoolsError::Manifest(format!(
            "mobile_entry slug must be 1..={MAX_MOBILE_TOOL_SLUG_BYTES} bytes"
        )));
    }
    let well_formed = slug.split('-').all(|segment| {
        !segment.is_empty()
            && segment
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
    });
    if !well_formed {
        return Err(AitoolsError::Manifest(
            "mobile_entry slug must be [a-z0-9] segments joined by single '-'".into(),
        ));
    }
    Ok(())
}

impl ManifestV2 {
    /// Whether this manifest declares delivery to `target` (`SPEC-003-R4`).
    #[must_use]
    pub fn supports_target(&self, target: PluginTarget) -> bool {
        self.targets.contains(&target)
    }
}
