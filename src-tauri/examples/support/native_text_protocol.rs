//! Private fixture stream: only presentation text and indexes cross it.

use serde::{Deserialize, Serialize};

#[derive(Debug, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum ListCommand {
    Filter { query: String },
    Select { revision: u64, index: usize },
    Close {},
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(tag = "event", rename_all = "snake_case", deny_unknown_fields)]
pub enum TextEvent {
    Rows { revision: u64, titles: Vec<String> },
    Complete { message: Option<String> },
    Window {},
    Destroyed {},
    Retired {},
}
