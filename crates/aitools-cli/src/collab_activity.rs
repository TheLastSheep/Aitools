//! Cross-device collaboration activity for the North Star metric (`SPEC-018-R2`).
//!
//! `aitools relay serve --activity-log <dir>` writes one `aitools-telemetry` record per served
//! session that did successful relay work: the activity kind, how many units, and a
//! pseudonymous peer tag. No payload, label or public key is logged (`SPEC-010`).
//! [`collab_weeks`] turns those records into per-ISO-week activity for this desktop, and
//! [`north_star`] computes the ratio over per-account weekly reports. Collecting those reports
//! across accounts needs the account/entitlement backend, which is outside this repository.

use std::collections::{BTreeMap, BTreeSet};

use aitools_relay::ActivityKind;
use aitools_telemetry::{LogRecord, TelemetryHandle};
use chrono::{DateTime, Datelike};
use serde::Serialize;
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};

/// `msg` of every collaboration activity record.
pub const COLLAB_EVENT: &str = "relay.collab_activity";
/// `source` of every collaboration activity record.
pub const COLLAB_SOURCE: &str = "relay";
const PEER_TAG_DOMAIN: &[u8] = b"aitools.relay.peer-tag.v1";

/// Stable pseudonymous tag for a pinned phone: 16 hex chars of a domain-separated SHA-256 of
/// its public key, so distinct phones can be counted without logging the key.
#[must_use]
pub fn peer_tag(public_key: &[u8; 32]) -> String {
    let digest = Sha256::new()
        .chain_update(PEER_TAG_DOMAIN)
        .chain_update(public_key)
        .finalize();
    digest[..8].iter().map(|b| format!("{b:02x}")).collect()
}

/// Records `count` successful units of `kind` from `peer`; does nothing when `count` is 0.
pub fn record_collab_activity(
    handle: &TelemetryHandle,
    peer: &[u8; 32],
    kind: ActivityKind,
    count: u64,
) {
    if count == 0 {
        return;
    }
    let mut fields = Map::new();
    fields.insert("peer".into(), Value::String(peer_tag(peer)));
    fields.insert("kind".into(), Value::String(kind.name().into()));
    fields.insert("count".into(), Value::from(count));
    handle.ingest_external("info", COLLAB_SOURCE, None, None, COLLAB_EVENT, fields);
}

/// Collaboration activity of this desktop in one ISO week.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CollabWeek {
    /// ISO week, e.g. `2026-W48`.
    pub iso_week: String,
    /// Distinct paired phones with at least one successful item or clip sync.
    pub active_phones: usize,
    /// Acknowledged items.
    pub items: u64,
    /// Answered clip batches.
    pub clip_syncs: u64,
}

/// Groups collaboration records by ISO week (UTC), oldest first. Other records and records
/// with an unreadable timestamp, peer, kind or count are ignored.
#[must_use]
pub fn collab_weeks(records: &[LogRecord]) -> Vec<CollabWeek> {
    let mut weeks: BTreeMap<(i32, u32), (BTreeSet<String>, u64, u64)> = BTreeMap::new();
    for record in records {
        if record.msg != COLLAB_EVENT || record.source != COLLAB_SOURCE {
            continue;
        }
        let Ok(ts) = DateTime::parse_from_rfc3339(&record.ts) else {
            continue;
        };
        let field = |key: &str| record.fields.get(key);
        let (Some(peer), Some(kind), Some(count)) = (
            field("peer").and_then(Value::as_str),
            field("kind").and_then(Value::as_str),
            field("count").and_then(Value::as_u64),
        ) else {
            continue;
        };
        let is_item = kind == ActivityKind::Item.name();
        if !is_item && kind != ActivityKind::ClipSync.name() {
            continue;
        }
        let week = ts.to_utc().iso_week();
        let entry = weeks.entry((week.year(), week.week())).or_default();
        if is_item {
            entry.1 += count;
        } else {
            entry.2 += count;
        }
        entry.0.insert(peer.to_owned());
    }
    weeks
        .into_iter()
        .map(|((year, week), (phones, items, clip_syncs))| CollabWeek {
            iso_week: format!("{year}-W{week:02}"),
            active_phones: phones.len(),
            items,
            clip_syncs,
        })
        .collect()
}

/// One account's activity in the measured ISO week.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccountWeek {
    /// Opaque account id.
    pub account: String,
    /// The desktop app was used this week.
    pub desktop_active: bool,
    /// At least one [`CollabWeek`] activity this week on any of the account's desktops.
    pub collab_active: bool,
}

/// North Star value for one ISO week.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct NorthStar {
    /// Distinct desktop-active accounts (denominator).
    pub desktop_active: usize,
    /// Distinct desktop-active accounts with collaboration activity (numerator).
    pub collab_active: usize,
    /// `collab_active / desktop_active`; `None` when no account was desktop-active.
    pub ratio: Option<f64>,
}

/// Cross-device collaboration weekly active ratio (`SPEC-018-R2`): of the distinct accounts
/// active on the desktop, the share with collaboration activity. Several reports for one
/// account (several desktops) are merged; accounts not active on the desktop are not counted.
#[must_use]
pub fn north_star(reports: &[AccountWeek]) -> NorthStar {
    let mut accounts: BTreeMap<&str, (bool, bool)> = BTreeMap::new();
    for report in reports {
        let entry = accounts.entry(report.account.as_str()).or_default();
        entry.0 |= report.desktop_active;
        entry.1 |= report.collab_active;
    }
    let desktop_active = accounts.values().filter(|(desk, _)| *desk).count();
    let collab_active = accounts
        .values()
        .filter(|(desk, collab)| *desk && *collab)
        .count();
    let ratio = (desktop_active > 0).then(|| ratio(collab_active, desktop_active));
    NorthStar {
        desktop_active,
        collab_active,
        ratio,
    }
}

fn ratio(part: usize, whole: usize) -> f64 {
    let as_f64 = |n: usize| f64::from(u32::try_from(n).unwrap_or(u32::MAX));
    as_f64(part) / as_f64(whole)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(ts: &str, peer: &str, kind: &str, count: u64) -> LogRecord {
        let mut fields = Map::new();
        fields.insert("peer".into(), peer.into());
        fields.insert("kind".into(), kind.into());
        fields.insert("count".into(), count.into());
        LogRecord {
            seq: 1,
            ts: ts.into(),
            level: "INFO".into(),
            trace_id: None,
            source: COLLAB_SOURCE.into(),
            plugin_id: None,
            span: None,
            duration_us: None,
            perf_anomaly: false,
            msg: COLLAB_EVENT.into(),
            fields,
        }
    }

    #[test]
    fn spec_018_r2_peer_tag_is_stable_short_and_not_the_key() {
        let key = [7u8; 32];
        let tag = peer_tag(&key);
        assert_eq!(tag, peer_tag(&key));
        assert_eq!(tag.len(), 16);
        assert_ne!(tag, peer_tag(&[8u8; 32]));
        assert!(!tag.contains("0707"), "tag must not embed the raw key");
    }

    #[test]
    fn spec_018_r2_groups_distinct_phones_by_iso_week() {
        let mut other = record("2026-11-25T08:00:00.000000Z", "a", "item", 1);
        other.msg = "something else".into();
        let records = [
            record("2026-11-23T00:00:00.000000Z", "a", "item", 2),
            record("2026-11-24T10:00:00.000000Z", "a", "clip_sync", 1),
            record("2026-11-29T23:59:59.000000Z", "b", "item", 1),
            // Thursday 2026-12-31 and Friday 2027-01-01 are both in ISO week 2026-W53.
            record("2026-12-31T12:00:00.000000Z", "a", "item", 1),
            record("2027-01-01T12:00:00.000000Z", "c", "clip_sync", 3),
            record("2027-01-04T00:00:00.000000Z", "a", "unknown", 9),
            record("yesterday", "a", "item", 1),
            other,
        ];
        assert_eq!(
            collab_weeks(&records),
            vec![
                CollabWeek {
                    iso_week: "2026-W48".into(),
                    active_phones: 2,
                    items: 3,
                    clip_syncs: 1,
                },
                CollabWeek {
                    iso_week: "2026-W53".into(),
                    active_phones: 2,
                    items: 1,
                    clip_syncs: 3,
                },
            ]
        );
    }

    #[test]
    fn spec_018_r2_north_star_counts_desktop_active_accounts_only() {
        let week = |account: &str, desktop_active, collab_active| AccountWeek {
            account: account.into(),
            desktop_active,
            collab_active,
        };
        assert_eq!(north_star(&[]).ratio, None);
        let value = north_star(&[
            week("u1", true, true),
            week("u2", true, false),
            // A second desktop of u2 with phone activity: u2 counts once, as collaborating.
            week("u2", false, true),
            week("u3", true, false),
            week("u4", true, false),
            // Phone activity without desktop use is outside the denominator.
            week("u5", false, true),
        ]);
        assert_eq!((value.desktop_active, value.collab_active), (4, 2));
        assert_eq!(value.ratio, Some(0.5));
    }
}
