//! Desktop receive loop (`SPEC-018-R5.6`, `R5.7`, `SPEC-018-R11`).

use std::io::{Read, Write};

use crate::counters::{ActivityKind, DropReason, RelayCounters};
use crate::error::{RelayError, Result};
use crate::message::{
    validate_clip_batch, ClipEntry, ClipOrigin, RelayItem, RelayMessage, ValidatedPayload,
    MAX_CLIP_BATCH,
};
use crate::session::RelaySession;

/// Desktop application hooks. Implementations MUST treat all input as untrusted data: no
/// opening URLs, running commands, writing the system clipboard or invoking AI tools.
pub trait RelayHandler {
    /// Handles a validated item (e.g. maps it to a `ContextEnvelope`).
    ///
    /// # Errors
    ///
    /// Any error is answered with `reject` carrying [`RelayError::reason`].
    fn on_item(
        &mut self,
        peer: &[u8; 32],
        item: &RelayItem,
        payload: ValidatedPayload,
    ) -> Result<()>;

    /// Merges validated mobile-origin entries and returns the desktop-origin entries to send back.
    ///
    /// # Errors
    ///
    /// Any error is answered with `reject` carrying [`RelayError::reason`].
    fn on_clips(&mut self, peer: &[u8; 32], entries: Vec<ClipEntry>) -> Result<Vec<ClipEntry>>;
}

fn reject(id: &str, e: &RelayError) -> RelayMessage {
    RelayMessage::Reject {
        id: id.into(),
        reason: e.reason().into(),
    }
}

/// Serves one authenticated session until the phone closes it.
///
/// Acknowledged items and answered clip batches are counted as [`ActivityKind`] activity
/// (`SPEC-018-R2`). Invalid items and clip batches are answered with `reject` and counted; malformed messages
/// are counted, rejected and skipped; unexpected `ack`/`reject` from the phone are counted and
/// ignored. AEAD and oversize failures are counted and close the session.
///
/// # Errors
///
/// [`RelayError::Aead`], [`RelayError::Oversized`], [`RelayError::Closed`] or
/// [`RelayError::Io`] — the caller drops the connection.
pub fn serve_session<S: Read + Write, H: RelayHandler>(
    session: &mut RelaySession<S>,
    peer: &[u8; 32],
    handler: &mut H,
    counters: &RelayCounters,
) -> Result<()> {
    loop {
        let msg = match session.recv() {
            Ok(Some(msg)) => msg,
            Ok(None) => return Ok(()),
            Err(e @ RelayError::Malformed(_)) => {
                counters.record_error(&e);
                session.send(&reject("", &e))?;
                continue;
            }
            Err(e) => {
                counters.record_error(&e);
                return Err(e);
            }
        };
        let reply = match msg {
            RelayMessage::Item(item) => {
                let outcome = item
                    .validate()
                    .inspect_err(|e| counters.record_error(e))
                    .and_then(|payload| handler.on_item(peer, &item, payload));
                match outcome {
                    Ok(()) => {
                        counters.record_activity(ActivityKind::Item);
                        RelayMessage::Ack { id: item.id }
                    }
                    Err(e) => reject(&item.id, &e),
                }
            }
            RelayMessage::Clips { entries } => {
                let outcome = validate_clip_batch(&entries, ClipOrigin::Mobile)
                    .inspect_err(|e| counters.record_error(e))
                    .and_then(|()| handler.on_clips(peer, entries));
                match outcome {
                    Ok(mut back) => {
                        counters.record_activity(ActivityKind::ClipSync);
                        back.retain(|e| e.origin == ClipOrigin::Desktop);
                        back.truncate(MAX_CLIP_BATCH);
                        RelayMessage::Clips { entries: back }
                    }
                    Err(e) => reject("", &e),
                }
            }
            RelayMessage::Ack { .. } | RelayMessage::Reject { .. } => {
                counters.increment(DropReason::Unexpected);
                continue;
            }
        };
        session.send(&reply)?;
    }
}
