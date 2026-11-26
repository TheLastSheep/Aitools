//! Test helper for `SPEC-018-R11` end-to-end runs: prepares and inspects a throwaway
//! `clipboard-history` LMDB directory for `aitools relay serve --clip-db`.
//!
//! ```text
//! cargo run -p aitools-cli --example clip_db -- seed <dir> <text>   # enable sync + one desktop clip
//! cargo run -p aitools-cli --example clip_db -- dump <dir>          # print every clip:* document as JSON
//! ```
//!
//! Never point it at the desktop app's own data directory: LMDB allows one owning process.

use std::path::Path;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use aitools_ai::clip_sync::{ClipStore, CLIP_DOC_PREFIX, CLIP_PLUGIN_ID};
use aitools_core::{Document, PluginDataQuery, StorageEngine};
use serde_json::json;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

fn seed(dir: &Path, text: &str) -> Result<()> {
    let storage = Arc::new(StorageEngine::open(dir)?);
    ClipStore::new(Arc::clone(&storage)).set_sync_enabled(true)?;
    let now = u64::try_from(SystemTime::now().duration_since(UNIX_EPOCH)?.as_millis())?;
    storage.put_doc(
        CLIP_PLUGIN_ID,
        Document {
            id: format!("{CLIP_DOC_PREFIX}{now}"),
            rev: None,
            data: json!({ "data": { "text": text, "pinned": false, "createdAt": now } }),
        },
    )?;
    Ok(())
}

fn dump(dir: &Path) -> Result<()> {
    let storage = StorageEngine::open(dir)?;
    let docs = storage.all_docs(
        CLIP_PLUGIN_ID,
        PluginDataQuery::Prefix(CLIP_DOC_PREFIX.into()),
    )?;
    let rows: Vec<_> = docs
        .into_iter()
        .map(|doc| json!({ "id": doc.id, "data": doc.data }))
        .collect();
    println!("{}", serde_json::to_string(&rows)?);
    Ok(())
}

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.as_slice() {
        [cmd, dir, text] if cmd == "seed" => seed(Path::new(dir), text),
        [cmd, dir] if cmd == "dump" => dump(Path::new(dir)),
        _ => Err("usage: clip_db seed <dir> <text> | clip_db dump <dir>".into()),
    }
}
