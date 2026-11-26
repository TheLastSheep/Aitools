//! Check the upstream settings workflow on a copy of its isolated acceptance database.

use std::{env, error::Error, fs, path::PathBuf};

use aitools_core::{PluginDataQuery, StorageEngine};
use serde_json::{json, Value};

const PLUGIN: &str = "bookmark-history-search";

fn main() -> Result<(), Box<dyn Error>> {
    let mut args = env::args_os().skip(1);
    let home: PathBuf = args
        .next()
        .ok_or("expected isolated settings fixture home")?
        .into();
    if args.next().is_some() || !home.join(".aitools-signed-bookmark-settings").is_file() {
        return Err("expected a marked isolated bookmark settings profile".into());
    }

    let source = home.join("Library/Application Support/dev.aitools.desktop/lmdb/data.mdb");
    let copy = tempfile::tempdir()?;
    fs::copy(source, copy.path().join("data.mdb"))?;
    let store = StorageEngine::open(copy.path())?;
    let docs = store.all_docs(PLUGIN, PluginDataQuery::All)?;
    let [doc] = docs.as_slice() else {
        return Err("expected only the settings document in the upstream namespace".into());
    };
    let raw = doc.payload()["value"]
        .as_str()
        .ok_or("expected a serialized dbStorage value")?;
    let config: Value = serde_json::from_str(raw)?;
    if doc.id != "source_config"
        || !doc.rev.as_deref().is_some_and(|rev| rev.starts_with("1-"))
        || config != json!({ "chrome": false, "edge": true, "firefox": true, "imported": true })
    {
        return Err("expected exactly one revision that disables only the Chrome source".into());
    }
    println!("PASS: one revisioned source_config with only Chrome disabled");
    Ok(())
}
