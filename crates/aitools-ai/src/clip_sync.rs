//! Desktop side of `clipboard-history` bidirectional sync (`SPEC-018-R11`).
//!
//! [`ClipStore`] maps the `clipboard-history` plugin's LMDB documents to relay
//! [`ClipEntry`]s. Sync is off until the user enables it (a plugin document, so the plugin UI
//! owns the toggle). Entries that [`looks_sensitive`] are dropped before they enter the
//! [`ClipHistory`], so they can never be sent. Received entries are only written as plugin
//! documents — never to the system clipboard (`R5.7`).

use std::collections::HashSet;
use std::sync::Arc;

use aitools_core::{Document, PluginDataQuery, StorageEngine};
use aitools_relay::{
    ClipEntry, ClipHistory, ClipOrigin, RelayError, RelayHandler, RelayItem, ValidatedPayload,
};
use serde_json::{json, Value};

use crate::relay_context::RelayInbox;

pub use aitools_relay::looks_sensitive;

/// Plugin id whose documents hold the desktop clipboard history.
pub const CLIP_PLUGIN_ID: &str = "clipboard-history";
/// Document id prefix used by the plugin for clipboard entries.
pub const CLIP_DOC_PREFIX: &str = "clip:";
/// Document holding `{ "enabled": bool }`; absent means off (R11 default).
pub const SYNC_SETTING_DOC: &str = "settings:relay-sync";

const MOBILE_DOC_PREFIX: &str = "clip:relay-";

fn storage_error(error: impl std::fmt::Display) -> RelayError {
    RelayError::Io(std::io::Error::other(error.to_string()))
}

fn valid_entry_id(id: &str) -> bool {
    (1..=64).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

/// Clipboard-history plugin documents viewed as a relay clip history.
#[derive(Clone)]
pub struct ClipStore {
    storage: Arc<StorageEngine>,
}

impl std::fmt::Debug for ClipStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ClipStore").finish_non_exhaustive()
    }
}

impl ClipStore {
    /// Wraps the shared plugin storage engine.
    #[must_use]
    pub fn new(storage: Arc<StorageEngine>) -> Self {
        Self { storage }
    }

    /// Whether the user enabled sync in the clipboard-history plugin.
    ///
    /// # Errors
    ///
    /// Returns [`RelayError::Io`] if the plugin storage cannot be read.
    pub fn sync_enabled(&self) -> Result<bool, RelayError> {
        let doc = self
            .storage
            .get_doc(CLIP_PLUGIN_ID, SYNC_SETTING_DOC)
            .map_err(storage_error)?;
        Ok(doc
            .and_then(|d| d.get_field("enabled").and_then(Value::as_bool))
            .unwrap_or(false))
    }

    /// Turns sync on or off (the same document the plugin UI writes).
    ///
    /// # Errors
    ///
    /// Returns [`RelayError::Io`] if the plugin storage cannot be read or written.
    pub fn set_sync_enabled(&self, enabled: bool) -> Result<(), RelayError> {
        let rev = self
            .storage
            .get_doc(CLIP_PLUGIN_ID, SYNC_SETTING_DOC)
            .map_err(storage_error)?
            .and_then(|d| d.rev);
        let doc = Document {
            id: SYNC_SETTING_DOC.to_owned(),
            rev,
            data: json!({ "data": { "enabled": enabled } }),
        };
        self.storage
            .put_doc(CLIP_PLUGIN_ID, doc)
            .map(|_| ())
            .map_err(storage_error)
    }

    fn documents(&self) -> Result<Vec<Document>, RelayError> {
        self.storage
            .all_docs(
                CLIP_PLUGIN_ID,
                PluginDataQuery::Prefix(CLIP_DOC_PREFIX.to_owned()),
            )
            .map_err(storage_error)
    }

    /// Builds the merged history from stored documents.
    ///
    /// Desktop entries use the document id suffix as entry id; sensitive desktop entries and
    /// documents whose id cannot be an entry id stay local and are skipped.
    ///
    /// # Errors
    ///
    /// Returns [`RelayError::Io`] if the plugin storage cannot be read.
    pub fn history(&self) -> Result<ClipHistory, RelayError> {
        let mut history = ClipHistory::default();
        for doc in self.documents()? {
            if let Some(entry) = to_entry(&doc) {
                history.insert(entry);
            }
        }
        Ok(history)
    }

    /// Merges mobile-origin entries into plugin documents and returns the desktop-origin
    /// entries to send back.
    ///
    /// # Errors
    ///
    /// Returns [`RelayError::Invalid`] (`clip_sync_disabled`) while sync is off, or
    /// [`RelayError::Io`] on storage failures.
    pub fn sync(&self, incoming: Vec<ClipEntry>) -> Result<Vec<ClipEntry>, RelayError> {
        if !self.sync_enabled()? {
            return Err(RelayError::Invalid("clip_sync_disabled"));
        }
        let docs = self.documents()?;
        let local_texts: HashSet<String> = docs.iter().map(doc_text).collect();
        let mut history = ClipHistory::default();
        for doc in &docs {
            if let Some(entry) = to_entry(doc) {
                history.insert(entry);
            }
        }
        let stored: HashSet<String> = history.entries().into_iter().map(|e| e.id).collect();
        history.merge(
            incoming
                .into_iter()
                .filter(|e| e.origin == ClipOrigin::Mobile),
        );
        for entry in history.outgoing(ClipOrigin::Mobile) {
            if stored.contains(&entry.id) || local_texts.contains(&entry.text) {
                continue;
            }
            let doc = Document {
                id: format!("{MOBILE_DOC_PREFIX}{}", entry.id),
                rev: None,
                data: json!({ "data": {
                    "text": entry.text,
                    "pinned": false,
                    "createdAt": entry.captured_at_ms,
                    "origin": "mobile",
                } }),
            };
            self.storage
                .put_doc(CLIP_PLUGIN_ID, doc)
                .map_err(storage_error)?;
        }
        Ok(history.outgoing(ClipOrigin::Desktop))
    }
}

fn doc_text(doc: &Document) -> String {
    doc.get_field("text")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned()
}

fn to_entry(doc: &Document) -> Option<ClipEntry> {
    let text = doc_text(doc);
    let captured_at_ms = doc.get_field("createdAt").and_then(Value::as_u64)?;
    // The id prefix, not a data field, marks relayed entries: plugin edits (pin) rewrite data.
    let mobile = doc.id.starts_with(MOBILE_DOC_PREFIX);
    let (id, origin) = if mobile {
        (doc.id.strip_prefix(MOBILE_DOC_PREFIX)?, ClipOrigin::Mobile)
    } else {
        if looks_sensitive(&text) {
            return None;
        }
        (doc.id.strip_prefix(CLIP_DOC_PREFIX)?, ClipOrigin::Desktop)
    };
    valid_entry_id(id).then(|| ClipEntry {
        id: id.to_owned(),
        text,
        origin,
        captured_at_ms,
    })
}

/// Desktop [`RelayHandler`] that maps items through [`RelayInbox`] and syncs clips through
/// the clipboard-history plugin storage.
#[derive(Debug)]
pub struct DesktopRelayHandler {
    inbox: RelayInbox,
    clips: ClipStore,
}

impl DesktopRelayHandler {
    /// Combines an item inbox with the plugin-backed clip store.
    #[must_use]
    pub fn new(inbox: RelayInbox, clips: ClipStore) -> Self {
        Self { inbox, clips }
    }

    /// The item inbox (drain envelopes from it after each session).
    pub fn inbox_mut(&mut self) -> &mut RelayInbox {
        &mut self.inbox
    }
}

impl RelayHandler for DesktopRelayHandler {
    fn on_item(
        &mut self,
        peer: &[u8; 32],
        item: &RelayItem,
        payload: ValidatedPayload,
    ) -> Result<(), RelayError> {
        self.inbox.on_item(peer, item, payload)
    }

    fn on_clips(
        &mut self,
        _peer: &[u8; 32],
        entries: Vec<ClipEntry>,
    ) -> Result<Vec<ClipEntry>, RelayError> {
        self.clips.sync(entries)
    }
}

#[cfg(test)]
mod tests;
