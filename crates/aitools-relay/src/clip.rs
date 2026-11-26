//! Clipboard-history merge rules (`SPEC-018-R11`).

use sha2::{Digest, Sha256};

use crate::message::{ClipEntry, ClipOrigin};

/// Default and maximum number of retained entries.
pub const DEFAULT_CLIP_CAPACITY: usize = 200;

/// A bounded, deduplicated clipboard history, newest first.
///
/// Entries are deduplicated by `id` and by SHA-256 of `text` (the earliest `captured_at_ms`
/// wins). [`ClipHistory::outgoing`] only returns entries of the local origin, so an entry is
/// never echoed back to the device it came from.
#[derive(Debug, Clone)]
pub struct ClipHistory {
    entries: Vec<(ClipEntry, [u8; 32])>,
    capacity: usize,
}

impl Default for ClipHistory {
    fn default() -> Self {
        Self::new(DEFAULT_CLIP_CAPACITY)
    }
}

impl ClipHistory {
    /// Creates an empty history holding at most `capacity` entries (clamped to 1..=200).
    #[must_use]
    pub fn new(capacity: usize) -> Self {
        Self {
            entries: Vec::new(),
            capacity: capacity.clamp(1, DEFAULT_CLIP_CAPACITY),
        }
    }

    /// Inserts a validated entry; returns `true` if the history changed.
    ///
    /// Invalid entries (see [`ClipEntry::validate`]) are ignored.
    pub fn insert(&mut self, entry: ClipEntry) -> bool {
        if entry.validate().is_err() || self.entries.iter().any(|(e, _)| e.id == entry.id) {
            return false;
        }
        let hash: [u8; 32] = Sha256::digest(entry.text.as_bytes()).into();
        if let Some(slot) = self.entries.iter_mut().find(|(_, h)| *h == hash) {
            if slot.0.captured_at_ms <= entry.captured_at_ms {
                return false;
            }
            slot.0 = entry;
        } else {
            self.entries.push((entry, hash));
        }
        self.entries.sort_by(|(a, _), (b, _)| {
            b.captured_at_ms
                .cmp(&a.captured_at_ms)
                .then_with(|| a.id.cmp(&b.id))
        });
        self.entries.truncate(self.capacity);
        true
    }

    /// Inserts every entry; returns how many changed the history.
    pub fn merge(&mut self, entries: impl IntoIterator<Item = ClipEntry>) -> usize {
        entries
            .into_iter()
            .filter(|e| self.insert(e.clone()))
            .count()
    }

    /// Entries, newest first.
    #[must_use]
    pub fn entries(&self) -> Vec<ClipEntry> {
        self.entries.iter().map(|(e, _)| e.clone()).collect()
    }

    /// Entries captured on `local` (newest first) — the only ones a device sends.
    #[must_use]
    pub fn outgoing(&self, local: ClipOrigin) -> Vec<ClipEntry> {
        self.entries
            .iter()
            .filter(|(e, _)| e.origin == local)
            .map(|(e, _)| e.clone())
            .collect()
    }

    /// Number of entries.
    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// `true` when empty.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn clip(id: &str, text: &str, origin: ClipOrigin, at: u64) -> ClipEntry {
        ClipEntry {
            id: id.into(),
            text: text.into(),
            origin,
            captured_at_ms: at,
        }
    }

    #[test]
    fn spec_018_r11_dedupes_orders_caps_and_never_echoes() {
        let mut h = ClipHistory::new(3);
        assert!(h.insert(clip("a", "one", ClipOrigin::Desktop, 10)));
        assert!(
            !h.insert(clip("a", "other", ClipOrigin::Desktop, 11)),
            "same id"
        );
        assert!(
            !h.insert(clip("b", "one", ClipOrigin::Mobile, 20)),
            "same text, later"
        );
        assert!(
            h.insert(clip("c", "one", ClipOrigin::Mobile, 5)),
            "same text, earlier wins"
        );
        assert_eq!(h.len(), 1);
        assert_eq!(h.entries()[0].id, "c");
        assert!(
            !h.insert(clip("d", " ", ClipOrigin::Mobile, 30)),
            "invalid ignored"
        );
        assert_eq!(
            h.merge([
                clip("e", "two", ClipOrigin::Desktop, 40),
                clip("f", "three", ClipOrigin::Mobile, 50),
                clip("g", "four", ClipOrigin::Desktop, 60)
            ]),
            3
        );
        let ids: Vec<_> = h.entries().into_iter().map(|e| e.id).collect();
        assert_eq!(ids, ["g", "f", "e"], "newest first, capped");
        let out: Vec<_> = h
            .outgoing(ClipOrigin::Desktop)
            .into_iter()
            .map(|e| e.id)
            .collect();
        assert_eq!(out, ["g", "e"], "mobile-origin entries are never sent back");
        assert_eq!(ClipHistory::new(10_000).capacity, DEFAULT_CLIP_CAPACITY);
    }
}
