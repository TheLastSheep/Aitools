//! `SPEC-018-R11`: `aitools relay serve --clip-db` syncs the `clipboard-history` plugin's LMDB
//! with a paired phone over real loopback TCP, and refuses clips without it.

use std::io::{self, Write};
use std::net::TcpStream;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::Duration;

use aitools_ai::clip_sync::{ClipStore, CLIP_PLUGIN_ID};
use aitools_cli::relay_serve::{serve_relay, RelayServeConfig};
use aitools_core::{Document, PluginDataQuery, StorageEngine};
use aitools_native::secrets::MemorySecretStore;
use aitools_relay::{
    bind_private, pair_as_phone, reconnect_as_phone, sync_clips, ClipEntry, ClipHistory,
    ClipOrigin, PairingPayload, RelayError, StaticKeypair,
};
use serde_json::{json, Value};

struct Lines {
    tx: Sender<String>,
    buf: Vec<u8>,
}

impl Write for Lines {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.buf.extend_from_slice(bytes);
        while let Some(end) = self.buf.iter().position(|&b| b == b'\n') {
            let line: Vec<u8> = self.buf.drain(..=end).collect();
            let _ = self
                .tx
                .send(String::from_utf8_lossy(&line[..end]).into_owned());
        }
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn next(rx: &Receiver<String>) -> Value {
    let line = rx.recv_timeout(Duration::from_secs(10)).unwrap();
    serde_json::from_str(&line).unwrap()
}

/// Starts a receiver for two connections (pairing + one sync) and pairs a phone.
fn paired_server(
    clip_db: Option<PathBuf>,
) -> (
    thread::JoinHandle<aitools_cli::Result<()>>,
    PairingPayload,
    StaticKeypair,
) {
    let listener = bind_private("127.0.0.1:0".parse().unwrap()).unwrap();
    let config = RelayServeConfig {
        advertise_host: None,
        scratch_dir: std::env::temp_dir(),
        max_sessions: Some(2),
        clip_db,
        activity_log: None,
    };
    let (tx, rx) = mpsc::channel();
    let server = thread::spawn(move || {
        let mut out = Lines {
            tx,
            buf: Vec::new(),
        };
        let store = Box::new(MemorySecretStore::default());
        serve_relay(listener, store, &config, &mut out, &mut io::sink())
    });
    let first = next(&rx);
    let qr = PairingPayload::parse(first["qr"].as_str().unwrap()).unwrap();
    let phone = StaticKeypair::generate().unwrap();
    drop(
        pair_as_phone(
            TcpStream::connect(qr.addr()).unwrap(),
            &phone,
            &qr,
            "测试手机",
        )
        .unwrap(),
    );
    assert_eq!(next(&rx)["event"], "paired");
    (server, qr, phone)
}

fn phone_history() -> ClipHistory {
    let mut history = ClipHistory::default();
    history.insert(ClipEntry {
        id: "m1".into(),
        text: "来自手机".into(),
        origin: ClipOrigin::Mobile,
        captured_at_ms: 500,
    });
    history
}

#[test]
fn spec_018_r11_relay_serve_syncs_clipboard_history_lmdb_both_ways() {
    let db = tempfile::tempdir().unwrap();
    {
        let storage = std::sync::Arc::new(StorageEngine::open(db.path()).unwrap());
        ClipStore::new(std::sync::Arc::clone(&storage))
            .set_sync_enabled(true)
            .unwrap();
        let doc = Document {
            id: "clip:1700".into(),
            rev: None,
            data: json!({ "data": { "text": "desktop note", "pinned": false, "createdAt": 400 } }),
        };
        storage.put_doc(CLIP_PLUGIN_ID, doc).unwrap();
    }

    let (server, qr, phone) = paired_server(Some(db.path().to_path_buf()));
    let mut history = phone_history();
    let stream = TcpStream::connect(qr.addr()).unwrap();
    let mut session = reconnect_as_phone(stream, &phone, &qr.desktop_pk).unwrap();
    assert_eq!(
        sync_clips(&mut session, &mut history, ClipOrigin::Mobile).unwrap(),
        1
    );
    drop(session);
    server.join().unwrap().unwrap();

    let desktop = history.outgoing(ClipOrigin::Desktop);
    assert_eq!(desktop.len(), 1);
    assert_eq!(
        (desktop[0].id.as_str(), desktop[0].text.as_str()),
        ("1700", "desktop note")
    );
    let storage = StorageEngine::open(db.path()).unwrap();
    let relayed = storage
        .all_docs(
            CLIP_PLUGIN_ID,
            PluginDataQuery::Prefix("clip:relay-".into()),
        )
        .unwrap();
    assert_eq!(relayed.len(), 1);
    assert_eq!(relayed[0].id, "clip:relay-m1");
    assert_eq!(relayed[0].get_field("text"), Some(&json!("来自手机")));
}

#[test]
fn spec_018_r11_relay_serve_without_clip_db_rejects_clips() {
    let (server, qr, phone) = paired_server(None);
    let mut history = phone_history();
    let stream = TcpStream::connect(qr.addr()).unwrap();
    let mut session = reconnect_as_phone(stream, &phone, &qr.desktop_pk).unwrap();
    let refused = sync_clips(&mut session, &mut history, ClipOrigin::Mobile);
    assert!(
        matches!(refused, Err(RelayError::Rejected(_))),
        "{refused:?}"
    );
    assert!(history.outgoing(ClipOrigin::Desktop).is_empty());
    drop(session);
    server.join().unwrap().unwrap();
}
