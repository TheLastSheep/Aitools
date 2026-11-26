//! Check an exact synthetic ToDo document, using only a copy of the signed test profile DB.

use std::{env, error::Error, fs, path::PathBuf};

use aitools_core::{PluginDataQuery, StorageEngine};

fn main() -> Result<(), Box<dyn Error>> {
    let mut args = env::args_os().skip(1);
    let home: PathBuf = args.next().ok_or("expected isolated fixture home")?.into();
    let task = args.next().ok_or("expected synthetic task text")?;
    let expected = task.to_str().ok_or("expected UTF-8 synthetic task text")?;
    if args.next().is_some()
        || expected != "persist"
        || !home.join(".aitools-signed-todo").is_file()
    {
        return Err("this probe only reads an isolated signed ToDo acceptance profile".into());
    }
    let source = home.join("Library/Application Support/dev.aitools.desktop/lmdb/data.mdb");
    let copy = tempfile::tempdir()?;
    fs::copy(source, copy.path().join("data.mdb"))?;
    let store = StorageEngine::open(copy.path())?;
    let docs = store.all_docs("todo-legacy", PluginDataQuery::Prefix("todo:".into()))?;
    let [doc] = docs.as_slice() else {
        return Err("expected exactly one ToDo document in the guest namespace".into());
    };
    let data = doc.payload();
    if data["text"].as_str() != Some(expected)
        || data["done"].as_bool() != Some(false)
        || !doc.rev.as_deref().is_some_and(|rev| rev.starts_with("1-"))
    {
        return Err("stored ToDo is not the exact newly created task with a revision".into());
    }
    println!("PASS: one exact unchecked ToDo with a storage-engine revision");
    Ok(())
}
