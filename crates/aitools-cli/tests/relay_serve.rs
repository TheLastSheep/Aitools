//! `SPEC-018-R5.8`: `aitools relay serve` pairs a phone, maps relayed items to envelopes and
//! refuses unpaired phones, over real loopback TCP with the real `aitools-relay` phone side.

use std::io::{self, Write};
use std::net::TcpStream;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::Duration;

use aitools_cli::collab_activity::collab_weeks;
use aitools_cli::relay_serve::{serve_relay, RelayServeConfig, SecretPinStore};
use aitools_native::secrets::MemorySecretStore;
use aitools_relay::{
    bind_private, fresh_id, pair_as_phone, reconnect_as_phone, send_item, ImageMime, ItemKind,
    PairingPayload, PinStore, PinnedDevice, RelayItem, StaticKeypair,
};
use aitools_telemetry::{ExportFilter, TelemetryConfig, TelemetryHandle};
use serde_json::Value;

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

const JPEG: [u8; 4] = [0xFF, 0xD8, 0xFF, 0xD9];

#[test]
fn spec_018_r5_8_relay_serve_pairs_maps_envelopes_and_refuses_unpaired_phones() {
    let listener = bind_private("127.0.0.1:0".parse().unwrap()).unwrap();
    let scratch = tempfile::tempdir().unwrap();
    let activity = tempfile::tempdir().unwrap();
    let config = RelayServeConfig {
        advertise_host: None,
        scratch_dir: scratch.path().to_path_buf(),
        max_sessions: Some(4),
        clip_db: None,
        activity_log: Some(activity.path().to_path_buf()),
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
    assert_eq!(first["event"], "pairing_qr");
    let qr = PairingPayload::parse(first["qr"].as_str().unwrap()).unwrap();
    let phone = StaticKeypair::generate().unwrap();
    let stream = TcpStream::connect(qr.addr()).unwrap();
    drop(pair_as_phone(stream, &phone, &qr, "测试手机").unwrap());
    let paired = next(&rx);
    assert_eq!(paired["event"], "paired");
    assert_eq!(paired["label"], "测试手机");
    let fresh = next(&rx);
    assert_eq!(fresh["event"], "pairing_qr");
    assert_ne!(fresh["qr"], first["qr"], "a consumed token is replaced");

    let send = |item: RelayItem| {
        let stream = TcpStream::connect(qr.addr()).unwrap();
        let mut session = reconnect_as_phone(stream, &phone, &qr.desktop_pk).unwrap();
        send_item(&mut session, &item).unwrap();
    };
    let url = "https://example.com/?a=1".to_owned();
    send(RelayItem::text(
        fresh_id().unwrap(),
        ItemKind::Scan,
        url.clone(),
        "app.tbox.scan".into(),
        7,
    ));
    let text = next(&rx);
    assert_eq!(text["event"], "envelope");
    let envelope = &text["envelope"];
    assert_eq!(envelope["selected_text"], url.as_str());
    assert_eq!(envelope["app_name"], "TBox");
    assert_eq!(envelope["bundle_id"], "app.tbox.scan");
    assert_eq!(envelope["captured_at_ms"], 7);

    let source = "app.tbox.image-privacy".to_owned();
    send(RelayItem::image(
        fresh_id().unwrap(),
        ImageMime::Jpeg,
        &JPEG,
        source,
        8,
    ));
    let image = next(&rx);
    let path = image["envelope"]["image_handle"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(path.starts_with(scratch.path().to_str().unwrap()));
    assert_eq!(std::fs::read(&path).unwrap(), JPEG);

    let stranger = StaticKeypair::generate().unwrap();
    let stream = TcpStream::connect(qr.addr()).unwrap();
    assert!(reconnect_as_phone(stream, &stranger, &qr.desktop_pk).is_err());
    let refused = next(&rx);
    assert_eq!(refused["event"], "connection_refused");
    assert_eq!(refused["reason"], "unpaired");
    server.join().unwrap().unwrap();

    // SPEC-018-R2: both items from the one paired phone are logged, with no payload or label.
    let log = TelemetryHandle::open_standalone(TelemetryConfig::new(activity.path())).unwrap();
    let records = log.query_records(&ExportFilter::default()).unwrap();
    let raw = serde_json::to_string(&records).unwrap();
    assert!(!raw.contains("测试手机"), "the phone label is not logged");
    assert!(
        !raw.contains("example.com"),
        "relayed content is not logged"
    );
    let weeks = collab_weeks(&records);
    assert!(!weeks.is_empty());
    assert!(weeks.iter().all(|w| w.active_phones == 1), "{weeks:?}");
    assert_eq!(weeks.iter().map(|w| w.items).sum::<u64>(), 2);
    assert_eq!(weeks.iter().map(|w| w.clip_syncs).sum::<u64>(), 0);
}

#[test]
fn spec_018_r5_8_relay_serve_refuses_a_public_advertised_host() {
    let listener = bind_private("127.0.0.1:0".parse().unwrap()).unwrap();
    let config = RelayServeConfig {
        advertise_host: Some("8.8.8.8".parse().unwrap()),
        scratch_dir: std::env::temp_dir(),
        max_sessions: Some(1),
        clip_db: None,
        activity_log: None,
    };
    let store = Box::new(MemorySecretStore::default());
    let mut out = Vec::<u8>::new();
    let err = serve_relay(listener, store, &config, &mut out, &mut io::sink()).unwrap_err();
    assert!(err.to_string().contains("bind"), "{err}");
    assert!(out.is_empty(), "no QR is printed for a public host");
}

#[test]
fn spec_018_r5_3_secret_pin_store_round_trips_pins_through_the_secret_store() {
    let pins = SecretPinStore::new(Box::new(MemorySecretStore::default()));
    let device = PinnedDevice {
        public_key: [3; 32],
        label: "p".into(),
        paired_at_ms: 1,
    };
    assert!(!pins.is_pinned(&[3; 32]).unwrap());
    pins.pin(device.clone()).unwrap();
    pins.pin(device.clone()).unwrap();
    assert_eq!(pins.list().unwrap(), vec![device]);
    assert!(pins.is_pinned(&[3; 32]).unwrap());
    assert!(pins.revoke(&[3; 32]).unwrap());
    assert!(!pins.revoke(&[3; 32]).unwrap());
    assert!(pins.list().unwrap().is_empty());
}
