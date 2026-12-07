use std::collections::BTreeSet;

use base64::{engine::general_purpose::STANDARD, Engine as _};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};

use super::invalid;
use crate::Result;

pub(super) const MAX_JSON: usize = 16 * 1024 * 1024;
pub(super) const MAX_RECORD: usize = 256 * 1024;
pub(super) const MAX_ITEMS: usize = 1000;

// Omission is allowed, explicit null is not: never normalize a supplied field away.
fn present_string<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> std::result::Result<Option<String>, D::Error> {
    String::deserialize(deserializer).map(Some)
}

/// Counts only; reports never include record identifiers or values.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Counts {
    pub settings: usize,
    pub plugins: usize,
    pub documents: usize,
    pub attachments: usize,
}

impl Counts {
    pub(super) fn is_empty(&self) -> bool {
        self == &Self::default()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum Source {
    Ztools,
    Utools,
    Aitools,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Settings {
    #[serde(
        default,
        deserialize_with = "present_string",
        skip_serializing_if = "Option::is_none"
    )]
    pub theme: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct SelectedDocument {
    pub id: String,
    pub value: Value,
    #[serde(
        default,
        deserialize_with = "present_string",
        skip_serializing_if = "Option::is_none"
    )]
    pub source_rev: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct SelectedAttachment {
    pub id: String,
    pub content_type: String,
    pub base64: String,
}

impl SelectedAttachment {
    pub fn decode(&self) -> Result<Vec<u8>> {
        if self.base64.len() > MAX_RECORD.div_ceil(3) * 4 {
            return Err(invalid("attachment exceeds 256 KiB"));
        }
        let bytes = STANDARD
            .decode(&self.base64)
            .map_err(|_| invalid("invalid attachment base64"))?;
        if bytes.len() > MAX_RECORD || STANDARD.encode(&bytes) != self.base64 {
            return Err(invalid(
                "attachment must be canonical base64 and at most 256 KiB",
            ));
        }
        Ok(bytes)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Selection {
    pub source_plugin_id: String,
    pub target_plugin_id: String,
    pub data_class: String,
    pub documents: Vec<SelectedDocument>,
    pub attachments: Vec<SelectedAttachment>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Snapshot {
    pub version: u32,
    pub source: Source,
    pub settings: Settings,
    pub plugins: Vec<Selection>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Bundle {
    pub version: u32,
    pub payload: Snapshot,
    pub payload_sha256: String,
    pub payload_bytes: usize,
    pub counts: Counts,
}

impl Bundle {
    pub fn new(payload: Snapshot) -> Result<Self> {
        payload.validate()?;
        let bytes = encode(&payload)?;
        check_size(bytes.len())?;
        Ok(Self {
            version: 1,
            counts: payload.counts(),
            payload,
            payload_sha256: digest(&bytes),
            payload_bytes: bytes.len(),
        })
    }

    pub fn validate(&self) -> Result<()> {
        if self.version != 1 {
            return Err(invalid("unsupported bundle version"));
        }
        self.payload.validate()?;
        let bytes = encode(&self.payload)?;
        if self.payload_sha256 != digest(&bytes)
            || self.payload_bytes != bytes.len()
            || self.counts != self.payload.counts()
        {
            return Err(invalid("bundle checksum, size or counts mismatch"));
        }
        Ok(())
    }
}

impl Snapshot {
    pub fn counts(&self) -> Counts {
        Counts {
            settings: usize::from(self.settings.theme.is_some()),
            plugins: self.plugins.len(),
            documents: self.plugins.iter().map(|p| p.documents.len()).sum(),
            attachments: self.plugins.iter().map(|p| p.attachments.len()).sum(),
        }
    }

    pub fn validate(&self) -> Result<()> {
        if self.version != 1 {
            return Err(invalid("unsupported snapshot version"));
        }
        validate_settings(&self.settings)?;
        let counts = self.counts();
        validate_counts(&counts)?;
        let mut sources = BTreeSet::new();
        let mut targets = BTreeSet::new();
        for plugin in &self.plugins {
            if !sources.insert(&plugin.source_plugin_id)
                || !targets.insert(&plugin.target_plugin_id)
            {
                return Err(invalid("duplicate plugin mapping"));
            }
            validate_selection(plugin)?;
        }
        check_size(encode(self)?.len())
    }
}

pub(super) fn validate_counts(counts: &Counts) -> Result<()> {
    if counts.plugins > MAX_ITEMS || counts.documents > MAX_ITEMS || counts.attachments > MAX_ITEMS
    {
        return Err(invalid("1000 plugin/document/attachment limit exceeded"));
    }
    Ok(())
}

pub(super) fn validate_settings(settings: &Settings) -> Result<()> {
    if settings
        .theme
        .as_deref()
        .is_some_and(|t| !matches!(t, "system" | "light" | "dark"))
    {
        return Err(invalid("unsupported theme"));
    }
    Ok(())
}

pub(super) fn validate_selection(plugin: &Selection) -> Result<()> {
    validate_id(&plugin.source_plugin_id, true)?;
    validate_id(&plugin.target_plugin_id, true)?;
    if plugin.source_plugin_id.ends_with("__dev") != plugin.target_plugin_id.ends_with("__dev") {
        return Err(invalid("development namespace must be preserved"));
    }
    if plugin.data_class != "non_sensitive" {
        return Err(invalid("explicit non_sensitive declaration required"));
    }
    let mut ids = BTreeSet::new();
    for doc in &plugin.documents {
        validate_id(&doc.id, false)?;
        if !ids.insert(&doc.id) {
            return Err(invalid("duplicate document ID"));
        }
        let fields = doc
            .value
            .as_object()
            .ok_or_else(|| invalid("document value must be an object of fields"))?;
        if fields.contains_key("_id") || fields.contains_key("_rev") {
            return Err(invalid(
                "document value cannot shadow local identity or revision",
            ));
        }
        validate_keys(&doc.value, 0)?;
        if let Some(rev) = &doc.source_rev {
            validate_source_rev(rev)?;
        }
        // Core serializes flattened fields plus _id and an 18-character first revision.
        let stored = aitools_core::Document {
            id: doc.id.clone(),
            rev: Some("1-0000000000000000".into()),
            data: doc.value.clone(),
        };
        if encode(&stored)?.len() > MAX_RECORD {
            return Err(invalid("stored document exceeds 256 KiB"));
        }
    }
    let mut ids = BTreeSet::new();
    for attachment in &plugin.attachments {
        validate_id(&attachment.id, false)?;
        if !ids.insert(&attachment.id) {
            return Err(invalid("duplicate attachment ID"));
        }
        let content_type = &attachment.content_type;
        if content_type.is_empty()
            || content_type.len() > 128
            || !content_type.contains('/')
            || !content_type
                .bytes()
                .all(|b| b.is_ascii_graphic() || b == b' ')
        {
            return Err(invalid("invalid attachment content type"));
        }
        attachment.decode()?;
    }
    Ok(())
}

pub(super) fn validate_source_rev(rev: &str) -> Result<()> {
    if rev.is_empty()
        || rev.len() > 128
        || !rev
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"-_.:".contains(&c))
    {
        return Err(invalid("invalid source revision provenance"));
    }
    Ok(())
}

fn validate_id(id: &str, plugin: bool) -> Result<()> {
    if id.is_empty()
        || id.len() > 128
        || !id.as_bytes()[0].is_ascii_alphanumeric()
        || !id.bytes().all(|b| {
            b.is_ascii_alphanumeric() || b"_-".contains(&b) || (!plugin && b".:".contains(&b))
        })
        || id.contains("..")
    {
        return Err(invalid("unsafe ID (use bounded ASCII identifiers)"));
    }
    if sensitive(id) {
        return Err(invalid("credential/account/session-like identity refused"));
    }
    Ok(())
}

fn sensitive(key: &str) -> bool {
    let normalized: String = key
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect();
    [
        "credential",
        "account",
        "session",
        "password",
        "passwd",
        "secret",
        "token",
        "cookie",
        "auth",
        "apikey",
        "accesskey",
        "privatekey",
        "keychain",
        "login",
        "bearer",
        "mnemonic",
        "seedphrase",
    ]
    .iter()
    .any(|part| normalized.contains(part))
        || matches!(normalized.as_str(), "key" | "keys" | "pwd")
}

fn validate_keys(value: &Value, depth: usize) -> Result<()> {
    if depth > 32 {
        return Err(invalid("document nesting limit exceeded"));
    }
    match value {
        Value::Object(map) => {
            for (key, value) in map {
                if !key.is_ascii() || key.chars().any(char::is_control) || sensitive(key) {
                    return Err(invalid(
                        "unsafe or credential/account/session-like nested key refused",
                    ));
                }
                validate_keys(value, depth + 1)?;
            }
        }
        Value::Array(items) => {
            for value in items {
                validate_keys(value, depth + 1)?;
            }
        }
        _ => {}
    }
    Ok(())
}

pub(super) fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

pub(super) fn encode(value: &impl Serialize) -> Result<Vec<u8>> {
    // Do not depend on whether another crate enabled serde_json/preserve_order.
    let value = serde_json::to_value(value).map_err(|_| invalid("JSON serialization failed"))?;
    let value = aitools_ai::harness::canonicalize_json(&value);
    serde_json::to_vec(&value).map_err(|_| invalid("JSON serialization failed"))
}

pub(super) fn check_size(bytes: usize) -> Result<()> {
    if bytes > MAX_JSON {
        return Err(invalid("16 MiB JSON budget exceeded"));
    }
    Ok(())
}
