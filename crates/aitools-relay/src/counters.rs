//! Per-reason drop counters and success activity counters without payload content
//! (`SPEC-018-R5.7`, `SPEC-018-R2`, `SPEC-010`).

use std::sync::atomic::{AtomicU64, Ordering};

use crate::error::RelayError;

/// Why a connection or message was dropped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DropReason {
    /// Handshake failed or unknown handshake mode.
    Handshake,
    /// Initiator key not pinned.
    Unpaired,
    /// Pairing token missing, expired or used.
    TokenExpired,
    /// Transport frame failed authentication (tamper / replay / reorder).
    Aead,
    /// Message over the size limit.
    Oversized,
    /// Undecodable or unknown message.
    Malformed,
    /// Payload violates validation rules.
    Invalid,
    /// Message type not expected in this direction.
    Unexpected,
}

const ALL: [DropReason; 8] = [
    DropReason::Handshake,
    DropReason::Unpaired,
    DropReason::TokenExpired,
    DropReason::Aead,
    DropReason::Oversized,
    DropReason::Malformed,
    DropReason::Invalid,
    DropReason::Unexpected,
];

impl DropReason {
    /// Stable counter name.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Handshake => "handshake",
            Self::Unpaired => "unpaired",
            Self::TokenExpired => "token_expired",
            Self::Aead => "aead",
            Self::Oversized => "oversized",
            Self::Malformed => "malformed",
            Self::Invalid => "invalid",
            Self::Unexpected => "unexpected",
        }
    }

    fn index(self) -> usize {
        ALL.iter().position(|r| *r == self).unwrap_or(0)
    }

    /// Maps an error to the counter it increments, if any.
    #[must_use]
    pub fn from_error(e: &RelayError) -> Option<Self> {
        match e {
            RelayError::Noise(_) | RelayError::UnknownMode(_) | RelayError::DesktopKeyMismatch => {
                Some(Self::Handshake)
            }
            RelayError::Unpaired => Some(Self::Unpaired),
            RelayError::TokenExpired => Some(Self::TokenExpired),
            RelayError::Aead => Some(Self::Aead),
            RelayError::Oversized(_) => Some(Self::Oversized),
            RelayError::Malformed(_) => Some(Self::Malformed),
            RelayError::Invalid(_) => Some(Self::Invalid),
            _ => None,
        }
    }
}

/// Successful relay work, counted for the cross-device North Star metric (`SPEC-018-R2`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActivityKind {
    /// An item was validated, accepted by the handler and acknowledged.
    Item,
    /// A clip batch was validated, merged and answered.
    ClipSync,
}

impl ActivityKind {
    /// Every kind, in a stable order.
    pub const ALL: [Self; 2] = [Self::Item, Self::ClipSync];

    /// Stable counter name.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Item => "item",
            Self::ClipSync => "clip_sync",
        }
    }

    fn index(self) -> usize {
        match self {
            Self::Item => 0,
            Self::ClipSync => 1,
        }
    }
}

/// Thread-safe drop and activity counters.
#[derive(Debug, Default)]
pub struct RelayCounters {
    counts: [AtomicU64; 8],
    activity: [AtomicU64; 2],
}

impl RelayCounters {
    /// Increments the counter for `reason`.
    pub fn increment(&self, reason: DropReason) {
        self.counts[reason.index()].fetch_add(1, Ordering::Relaxed);
    }

    /// Increments the counter mapped from `e`, if any.
    pub fn record_error(&self, e: &RelayError) {
        if let Some(reason) = DropReason::from_error(e) {
            self.increment(reason);
        }
    }

    /// Current value for `reason`.
    #[must_use]
    pub fn get(&self, reason: DropReason) -> u64 {
        self.counts[reason.index()].load(Ordering::Relaxed)
    }

    /// `(name, value)` for every reason, in a stable order.
    #[must_use]
    pub fn snapshot(&self) -> Vec<(&'static str, u64)> {
        ALL.iter().map(|r| (r.name(), self.get(*r))).collect()
    }

    /// Counts one successful unit of relay work.
    pub fn record_activity(&self, kind: ActivityKind) {
        self.activity[kind.index()].fetch_add(1, Ordering::Relaxed);
    }

    /// Successful units of `kind` so far.
    #[must_use]
    pub fn activity(&self, kind: ActivityKind) -> u64 {
        self.activity[kind.index()].load(Ordering::Relaxed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spec_018_r2_activity_is_counted_apart_from_drops() {
        let counters = RelayCounters::default();
        counters.record_activity(ActivityKind::Item);
        counters.record_activity(ActivityKind::Item);
        counters.record_activity(ActivityKind::ClipSync);
        counters.increment(DropReason::Invalid);
        assert_eq!(counters.activity(ActivityKind::Item), 2);
        assert_eq!(counters.activity(ActivityKind::ClipSync), 1);
        assert_eq!(counters.get(DropReason::Invalid), 1);
        assert!(counters
            .snapshot()
            .iter()
            .all(|(name, _)| !["item", "clip_sync"].contains(name)));
    }
}
