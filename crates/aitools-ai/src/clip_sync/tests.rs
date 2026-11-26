use std::sync::Arc;

use aitools_core::{Document, PluginDataQuery, StorageEngine};
use aitools_relay::{ClipEntry, ClipOrigin, RelayError};
use serde_json::json;

use super::{ClipStore, CLIP_PLUGIN_ID};

fn store() -> (tempfile::TempDir, ClipStore, Arc<StorageEngine>) {
    let dir = tempfile::tempdir().unwrap();
    let storage = Arc::new(StorageEngine::open(dir.path()).unwrap());
    (dir, ClipStore::new(Arc::clone(&storage)), storage)
}

fn put_clip(storage: &StorageEngine, id: &str, text: &str, at: u64) {
    let doc = Document {
        id: id.to_owned(),
        rev: None,
        data: json!({ "data": { "text": text, "pinned": false, "createdAt": at } }),
    };
    storage.put_doc(CLIP_PLUGIN_ID, doc).unwrap();
}

fn mobile(id: &str, text: &str, at: u64) -> ClipEntry {
    ClipEntry {
        id: id.to_owned(),
        text: text.to_owned(),
        origin: ClipOrigin::Mobile,
        captured_at_ms: at,
    }
}

#[test]
fn spec_018_r11_sync_is_off_by_default_and_refuses_clips() {
    let (_dir, store, storage) = store();
    put_clip(&storage, "clip:1", "hello", 1);
    assert!(!store.sync_enabled().unwrap());
    assert!(matches!(
        store.sync(vec![mobile("m1", "from phone", 2)]),
        Err(RelayError::Invalid("clip_sync_disabled"))
    ));
    let docs = storage
        .all_docs(CLIP_PLUGIN_ID, PluginDataQuery::All)
        .unwrap();
    assert_eq!(docs.len(), 1, "nothing written while disabled");
}

#[test]
fn spec_018_r11_merges_mobile_entries_returns_desktop_entries_and_filters_secrets() {
    let (_dir, store, storage) = store();
    store.set_sync_enabled(true).unwrap();
    store.set_sync_enabled(true).unwrap();
    assert!(store.sync_enabled().unwrap());
    put_clip(&storage, "clip:100", "desktop note", 100);
    put_clip(
        &storage,
        "clip:101",
        &["pass", "word=", "hunter2"].concat(),
        101,
    );
    put_clip(&storage, "clip:102", "shared text", 102);

    let back = store
        .sync(vec![
            mobile("m1", "from phone", 200),
            mobile("m2", "shared text", 300),
            ClipEntry {
                origin: ClipOrigin::Desktop,
                ..mobile("spoof", "pretends desktop", 400)
            },
        ])
        .unwrap();
    let ids: Vec<&str> = back.iter().map(|e| e.id.as_str()).collect();
    assert_eq!(
        ids,
        ["102", "100"],
        "secret stays local; only desktop origin goes back"
    );
    assert!(back.iter().all(|e| e.origin == ClipOrigin::Desktop));

    let docs = storage
        .all_docs(
            CLIP_PLUGIN_ID,
            PluginDataQuery::Prefix("clip:relay-".into()),
        )
        .unwrap();
    let texts: Vec<String> = docs
        .iter()
        .map(|d| d.get_field("text").unwrap().as_str().unwrap().to_owned())
        .collect();
    assert_eq!(
        texts,
        ["from phone"],
        "dedupe by text; spoofed origin ignored"
    );

    // A second sync with the same batch writes nothing new and never echoes mobile entries.
    let again = store.sync(vec![mobile("m1", "from phone", 200)]).unwrap();
    assert_eq!(again.len(), 2);
    let history = store.history().unwrap();
    assert_eq!(history.outgoing(ClipOrigin::Mobile).len(), 1);
    assert_eq!(
        storage
            .all_docs(
                CLIP_PLUGIN_ID,
                PluginDataQuery::Prefix("clip:relay-".into())
            )
            .unwrap()
            .len(),
        1
    );
}

#[test]
fn spec_018_r11_pinning_a_relayed_entry_in_the_plugin_never_echoes_it_back() {
    let (_dir, store, storage) = store();
    store.set_sync_enabled(true).unwrap();
    store.sync(vec![mobile("m1", "from phone", 200)]).unwrap();
    let doc = storage
        .get_doc(CLIP_PLUGIN_ID, "clip:relay-m1")
        .unwrap()
        .unwrap();
    // The plugin's pin button rewrites data without the `origin` field.
    let pinned = Document {
        id: doc.id,
        rev: doc.rev,
        data: json!({ "data": { "text": "from phone", "pinned": true, "createdAt": 200 } }),
    };
    storage.put_doc(CLIP_PLUGIN_ID, pinned).unwrap();
    assert!(store.sync(Vec::new()).unwrap().is_empty());
}
