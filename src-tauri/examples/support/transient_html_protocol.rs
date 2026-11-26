//! Private, fixture-only vocabulary for the native-editor to HTML control.

use serde::{Deserialize, Serialize};

pub const FIXTURE: &str = "aitools-split-html-fixture";
pub const FIRST: &str = "first";
pub const FIRST_QUERY: &str = "split-html-first";

#[derive(Debug, Deserialize, Serialize)]
#[serde(tag = "event", rename_all = "snake_case", deny_unknown_fields)]
pub enum HtmlEvent {
    Opened {
        first_us: u64,
        reuse_us: u64,
        entries: usize,
    },
    IndexedOpened {
        first_us: u64,
        entries: usize,
    },
    Retired {},
}
