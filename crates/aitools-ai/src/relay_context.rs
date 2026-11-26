//! Phone→desktop relay items mapped to [`ContextEnvelope`] (`SPEC-018-R5.6`, `R5.7`, `R11`).
//!
//! [`RelayInbox`] is the desktop [`RelayHandler`]: it only records envelopes and merges
//! clipboard-history entries. It never opens URLs, runs commands, writes the system clipboard
//! or invokes AI tools; anything triggered later by the user still passes `PolicyGuard`
//! (`INV-SEC-04`).

use std::fs::OpenOptions;
use std::io::Write as _;
use std::path::{Path, PathBuf};

use aitools_relay::{
    fresh_id, ClipEntry, ClipHistory, ClipOrigin, RelayError, RelayHandler, RelayItem,
    ValidatedPayload,
};

use crate::context_fusion::ContextEnvelope;

/// `app_name` recorded for every relayed envelope.
pub const RELAY_APP_NAME: &str = "TBox";

/// Maps a validated relay item to a fresh [`ContextEnvelope`].
///
/// Text kinds go to `selected_text`. Images are written once (`create_new`) into
/// `scratch_dir` — the per-session scratchpad directory, never a plugin database — and the
/// envelope carries that path in `image_handle`.
///
/// # Errors
///
/// Returns [`RelayError::Random`] if no trace id can be generated, or [`RelayError::Io`] if
/// the scratchpad directory cannot be created or the image cannot be written.
pub fn relay_item_to_envelope(
    item: &RelayItem,
    payload: ValidatedPayload,
    scratch_dir: &Path,
) -> Result<ContextEnvelope, RelayError> {
    let trace_id = fresh_id()?;
    let mut envelope = ContextEnvelope {
        trace_id,
        app_name: Some(RELAY_APP_NAME.to_owned()),
        bundle_id: Some(item.source_tool.clone()),
        captured_at_ms: Some(item.captured_at_ms),
        ..ContextEnvelope::default()
    };
    match payload {
        ValidatedPayload::Text { text, .. } => envelope.selected_text = Some(text),
        ValidatedPayload::Image { mime, bytes } => {
            let path =
                write_scratch_image(scratch_dir, &envelope.trace_id, mime.extension(), &bytes)?;
            envelope.image_handle = Some(path.to_string_lossy().into_owned());
        }
    }
    Ok(envelope)
}

fn write_scratch_image(
    dir: &Path,
    trace_id: &str,
    ext: &str,
    bytes: &[u8],
) -> Result<PathBuf, RelayError> {
    std::fs::create_dir_all(dir)?;
    let path = dir.join(format!("relay-{trace_id}.{ext}"));
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    Ok(path)
}

/// Desktop relay handler: records envelopes and merges clipboard history.
#[derive(Debug)]
pub struct RelayInbox {
    scratch_dir: PathBuf,
    envelopes: Vec<ContextEnvelope>,
    history: ClipHistory,
}

impl RelayInbox {
    /// Creates an inbox that writes relayed images under `scratch_dir`.
    #[must_use]
    pub fn new(scratch_dir: impl Into<PathBuf>, history: ClipHistory) -> Self {
        Self {
            scratch_dir: scratch_dir.into(),
            envelopes: Vec::new(),
            history,
        }
    }

    /// Removes and returns the envelopes received so far, oldest first.
    pub fn drain_envelopes(&mut self) -> Vec<ContextEnvelope> {
        std::mem::take(&mut self.envelopes)
    }

    /// The merged clipboard history (desktop and mobile origins).
    #[must_use]
    pub fn history(&self) -> &ClipHistory {
        &self.history
    }

    /// Records a locally captured desktop clipboard entry; returns whether it changed history.
    pub fn record_local_clip(&mut self, entry: ClipEntry) -> bool {
        entry.origin == ClipOrigin::Desktop && self.history.insert(entry)
    }
}

impl RelayHandler for RelayInbox {
    fn on_item(
        &mut self,
        _peer: &[u8; 32],
        item: &RelayItem,
        payload: ValidatedPayload,
    ) -> Result<(), RelayError> {
        let envelope = relay_item_to_envelope(item, payload, &self.scratch_dir)?;
        self.envelopes.push(envelope);
        Ok(())
    }

    fn on_clips(
        &mut self,
        _peer: &[u8; 32],
        entries: Vec<ClipEntry>,
    ) -> Result<Vec<ClipEntry>, RelayError> {
        self.history.merge(entries);
        Ok(self.history.outgoing(ClipOrigin::Desktop))
    }
}
