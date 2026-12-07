//! Read-only checks for this repository's own `.atp` pack manifest (`SPEC-009-R1`).
//!
//! `.atp` is an aitools ZIP written by `pack_plugin`, not a zTools package. Only the
//! per-file SHA-256 list is verified against the archive members. The `signature`
//! string is reported verbatim and never treated as authenticated provenance:
//! `pack_plugin` labels a keyed SHA-256 digest `ed25519-sha256:`, and no verifier here
//! can check it. Nothing in this module executes, extracts or enables a plugin.
use super::*;
use sha2::{Digest, Sha256};

/// Root member that `pack_plugin` always writes into an `.atp` archive.
pub(super) const PACK_MANIFEST: &str = "ATTOOLS-SIGNATURE.json";

/// Verified pack metadata; the caller cross-checks `plugin_id` against `plugin.json`.
pub(super) struct Pack {
    pub(super) plugin_id: String,
}

fn sha256_hex(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn is_sha256_hex(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn member<'a>(object: &'a serde_json::Map<String, Value>, key: &str) -> Result<&'a Value> {
    object
        .get(key)
        .ok_or_else(|| refusal(format!("ATTOOLS-SIGNATURE.json requires member {key:?}")))
}

fn text<'a>(value: &'a Value, what: &str) -> Result<&'a str> {
    value
        .as_str()
        .ok_or_else(|| refusal(format!("ATTOOLS-SIGNATURE.json {what} must be a string")))
}

/// Require the exact `pack_plugin` shape, with no unknown or duplicate members.
fn pack_object(raw: &[u8]) -> Result<serde_json::Map<String, Value>> {
    let value: Value = crate::offline_migration::strict_json::decode(raw).map_err(|_| {
        refusal("ATTOOLS-SIGNATURE.json is malformed JSON or contains duplicate members")
    })?;
    let object = value
        .as_object()
        .ok_or_else(|| refusal("ATTOOLS-SIGNATURE.json must be a JSON object"))?;
    for key in object.keys() {
        if !matches!(key.as_str(), "pluginId" | "files" | "signature") {
            return Err(refusal(format!(
                "unexpected ATTOOLS-SIGNATURE.json member: {key:?}"
            )));
        }
    }
    Ok(object.clone())
}

/// Verify that the archive is exactly the file set the pack manifest declares.
pub(super) fn verify(
    package: &Package,
    max_manifest_bytes: u64,
    report: &mut LegacyEntryReport,
) -> Result<Pack> {
    let raw = package
        .members
        .iter()
        .find(|m| m.relative == Path::new(PACK_MANIFEST))
        .and_then(|m| m.bytes.as_deref())
        .ok_or_else(|| {
            refusal(".atp requires a root regular ATTOOLS-SIGNATURE.json written by pack_plugin")
        })?;
    if raw.len() as u64 > max_manifest_bytes {
        return Err(refusal("ATTOOLS-SIGNATURE.json byte limit exceeded"));
    }
    let object = pack_object(raw)?;
    let plugin_id = text(member(&object, "pluginId")?, "pluginId")?;
    if plugin_id.trim().is_empty() {
        return Err(refusal("ATTOOLS-SIGNATURE.json pluginId must not be empty"));
    }
    let signature = match object.get("signature") {
        None | Some(Value::Null) => None,
        Some(Value::String(value)) => Some(value.clone()),
        Some(_) => {
            return Err(refusal(
                "ATTOOLS-SIGNATURE.json signature must be a string or null",
            ))
        }
    };
    let files = member(&object, "files")?
        .as_array()
        .ok_or_else(|| refusal("ATTOOLS-SIGNATURE.json files must be an array"))?;
    let mut declared: BTreeMap<String, String> = BTreeMap::new();
    for item in files {
        let item = item
            .as_object()
            .ok_or_else(|| refusal("ATTOOLS-SIGNATURE.json files entries must be objects"))?;
        for key in item.keys() {
            if !matches!(key.as_str(), "path" | "sha256") {
                return Err(refusal(format!("unexpected pack file member: {key:?}")));
            }
        }
        let path = text(member(item, "path")?, "files[].path")?;
        let digest = text(member(item, "sha256")?, "files[].sha256")?;
        if declared
            .insert(path.to_owned(), digest.to_owned())
            .is_some()
        {
            return Err(refusal(format!("duplicate pack file path: {path:?}")));
        }
    }
    for member in package.members.iter().filter(|m| m.bytes.is_some()) {
        let path = member
            .relative
            .to_str()
            .ok_or_else(|| refusal("non-UTF-8 pack member path"))?;
        if path == PACK_MANIFEST {
            continue;
        }
        let expected = declared.remove(path).ok_or_else(|| {
            refusal(format!(
                "archive file is not declared by the pack manifest: {path:?}"
            ))
        })?;
        if !is_sha256_hex(&expected) {
            return Err(refusal(format!(
                "pack sha256 must be 64 lowercase hex digits: {path:?}"
            )));
        }
        let actual = sha256_hex(member.bytes.as_deref().unwrap_or_default());
        if actual != expected {
            return Err(refusal(format!("pack sha256 mismatch for {path:?}")));
        }
    }
    if let Some((path, _)) = declared.iter().next() {
        return Err(refusal(format!(
            "pack manifest declares a file absent from the archive: {path:?}"
        )));
    }
    report.risks.push(match &signature {
        Some(value) => format!(
            "ATTOOLS-SIGNATURE.json declares {value:?}; pack_plugin computes a keyed SHA-256 digest labelled ed25519-sha256, so this preflight verifies only the per-file SHA-256 list and does NOT verify authenticity"
        ),
        None => "ATTOOLS-SIGNATURE.json has no signature; per-file SHA-256 values were verified, which is integrity only, not authenticated provenance".to_owned(),
    });
    Ok(Pack {
        plugin_id: plugin_id.to_owned(),
    })
}
