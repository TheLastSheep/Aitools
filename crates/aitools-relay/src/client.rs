//! Phone-side operations over an established session (`SPEC-018-R5`, `R11`, `R12`).

use std::io::{Read, Write};

use crate::clip::ClipHistory;
use crate::error::{RelayError, Result};
use crate::message::{validate_clip_batch, ClipOrigin, RelayItem, RelayMessage, MAX_CLIP_BATCH};
use crate::session::RelaySession;

/// Validates `item` locally, sends it, and waits for the desktop's `ack`.
///
/// # Errors
///
/// [`RelayError::Invalid`] before sending; [`RelayError::Rejected`] with the desktop's reason;
/// [`RelayError::Malformed`] for an unexpected reply; transport errors otherwise.
pub fn send_item<S: Read + Write>(session: &mut RelaySession<S>, item: &RelayItem) -> Result<()> {
    item.validate()?;
    session.send(&RelayMessage::Item(item.clone()))?;
    match session.recv()? {
        Some(RelayMessage::Ack { id }) if id == item.id => Ok(()),
        Some(RelayMessage::Reject { reason, .. }) => Err(RelayError::Rejected(reason)),
        Some(_) => Err(RelayError::Malformed("unexpected reply".into())),
        None => Err(RelayError::Closed),
    }
}

/// Sends local-origin entries and merges the peer's reply; returns how many entries changed.
///
/// The reply must contain only entries of the other origin.
///
/// # Errors
///
/// [`RelayError::Invalid`] if the reply violates `SPEC-018-R11`; [`RelayError::Rejected`];
/// [`RelayError::Malformed`]; transport errors otherwise.
pub fn sync_clips<S: Read + Write>(
    session: &mut RelaySession<S>,
    history: &mut ClipHistory,
    local: ClipOrigin,
) -> Result<usize> {
    let mut entries = history.outgoing(local);
    entries.truncate(MAX_CLIP_BATCH);
    session.send(&RelayMessage::Clips { entries })?;
    let remote = match local {
        ClipOrigin::Desktop => ClipOrigin::Mobile,
        ClipOrigin::Mobile => ClipOrigin::Desktop,
    };
    match session.recv()? {
        Some(RelayMessage::Clips { entries }) => {
            validate_clip_batch(&entries, remote)?;
            Ok(history.merge(entries))
        }
        Some(RelayMessage::Reject { reason, .. }) => Err(RelayError::Rejected(reason)),
        Some(_) => Err(RelayError::Malformed("unexpected reply".into())),
        None => Err(RelayError::Closed),
    }
}
