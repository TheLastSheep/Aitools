//! Loopback TCP end-to-end tests for `SPEC-018-R5` / `R11` (fixture: real sockets on 127.0.0.1).

use std::io::{self, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use aitools_relay::*;

type R<T> = std::result::Result<T, Box<dyn std::error::Error>>;

const JPEG: [u8; 4] = [0xFF, 0xD8, 0xFF, 0xD9];

#[derive(Default)]
struct Desk {
    items: Vec<(RelayItem, ValidatedPayload)>,
    history: ClipHistory,
}

impl RelayHandler for Desk {
    fn on_item(
        &mut self,
        _peer: &[u8; 32],
        item: &RelayItem,
        payload: ValidatedPayload,
    ) -> Result<()> {
        if item.source_tool == "app.tbox.refuse" {
            return Err(RelayError::Invalid("handler_refused"));
        }
        self.items.push((item.clone(), payload));
        Ok(())
    }

    fn on_clips(&mut self, _peer: &[u8; 32], entries: Vec<ClipEntry>) -> Result<Vec<ClipEntry>> {
        self.history.merge(entries);
        Ok(self.history.outgoing(ClipOrigin::Desktop))
    }
}

struct Desktop {
    keypair: StaticKeypair,
    pins: MemoryPinStore,
    authority: PairingAuthority,
    counters: RelayCounters,
    desk: Mutex<Desk>,
    listener: TcpListener,
}

impl Desktop {
    fn new() -> R<Arc<Self>> {
        let listener = bind_private("127.0.0.1:0".parse()?)?;
        Ok(Arc::new(Self {
            keypair: StaticKeypair::generate()?,
            pins: MemoryPinStore::default(),
            authority: PairingAuthority::new(),
            counters: RelayCounters::default(),
            desk: Mutex::new(Desk::default()),
            listener,
        }))
    }

    fn addr(&self) -> R<SocketAddr> {
        Ok(self.listener.local_addr()?)
    }

    fn qr(&self, now_ms: u64) -> R<PairingPayload> {
        let addr = self.addr()?;
        Ok(PairingPayload {
            host: addr.ip(),
            port: addr.port(),
            desktop_pk: self.keypair.public(),
            token: self.authority.issue(now_ms)?,
        })
    }

    /// Accepts and serves exactly one connection on a background thread.
    fn serve_one(
        self: &Arc<Self>,
        now_ms: u64,
    ) -> thread::JoinHandle<Result<Option<PinnedDevice>>> {
        let me = Arc::clone(self);
        thread::spawn(move || {
            let (stream, _) = me.listener.accept()?;
            stream.set_read_timeout(Some(Duration::from_secs(10)))?;
            stream.set_write_timeout(Some(Duration::from_secs(10)))?;
            let ctx = AcceptContext {
                keypair: &me.keypair,
                pins: &me.pins,
                authority: &me.authority,
                counters: &me.counters,
                now_ms,
            };
            let mut accepted = accept(stream, &ctx)?;
            let mut desk = me.desk.lock().map_err(|_| RelayError::Poisoned)?;
            serve_session(
                &mut accepted.session,
                &accepted.peer,
                &mut *desk,
                &me.counters,
            )?;
            Ok(accepted.newly_paired)
        })
    }
}

fn connect(addr: SocketAddr) -> R<TcpStream> {
    let s = TcpStream::connect(addr)?;
    s.set_read_timeout(Some(Duration::from_secs(10)))?;
    Ok(s)
}

fn join<T>(h: thread::JoinHandle<Result<T>>) -> R<Result<T>> {
    h.join().map_err(|_| "desktop thread panicked".into())
}

fn text(id: &str, kind: ItemKind, body: &str) -> RelayItem {
    RelayItem::text(
        id.into(),
        kind,
        body.into(),
        "app.tbox.scan".into(),
        1_700_000_000_000,
    )
}

#[test]
fn spec_018_r5_pair_send_reconnect_and_reject_over_loopback() -> R<()> {
    let desktop = Desktop::new()?;
    let phone = StaticKeypair::generate()?;
    let qr = PairingPayload::parse(&desktop.qr(1_000)?.to_qr_text()?)?;

    let server = desktop.serve_one(2_000);
    let mut session = pair_as_phone(connect(qr.addr())?, &phone, &qr, "Redmi 测试机")?;
    send_item(
        &mut session,
        &text("s1", ItemKind::Scan, "https://example.com/?q=1"),
    )?;
    let img = RelayItem::image(
        "i1".into(),
        ImageMime::Jpeg,
        &JPEG,
        "app.tbox.image-privacy".into(),
        2,
    );
    send_item(&mut session, &img)?;
    let refused = RelayItem::text(
        "r1".into(),
        ItemKind::Text,
        "x".into(),
        "app.tbox.refuse".into(),
        3,
    );
    match send_item(&mut session, &refused) {
        Err(RelayError::Rejected(reason)) => assert_eq!(reason, "handler_refused"),
        other => panic!("expected reject, got {other:?}"),
    }
    drop(session);
    let paired = join(server)??.ok_or("pairing not reported")?;
    assert_eq!(paired.public_key, phone.public());
    assert_eq!(paired.label, "Redmi 测试机");
    assert!(desktop.pins.is_pinned(&phone.public())?);

    let server = desktop.serve_one(500_000);
    let mut session = reconnect_as_phone(connect(qr.addr())?, &phone, &qr.desktop_pk)?;
    assert_eq!(session.remote_static(), Some(desktop.keypair.public()));
    send_item(&mut session, &text("t2", ItemKind::Text, "OCR 结果"))?;
    drop(session);
    assert!(join(server)??.is_none(), "reconnect is not a new pairing");

    let desk = desktop.desk.lock().map_err(|_| "poisoned")?;
    let ids: Vec<_> = desk.items.iter().map(|(i, _)| i.id.as_str()).collect();
    assert_eq!(ids, ["s1", "i1", "t2"]);
    assert_eq!(
        desk.items[1].1,
        ValidatedPayload::Image {
            mime: ImageMime::Jpeg,
            bytes: JPEG.to_vec()
        }
    );
    Ok(())
}

#[test]
fn spec_018_r5_wrong_reused_or_expired_token_and_key_mismatch_fail() -> R<()> {
    let desktop = Desktop::new()?;
    let phone = StaticKeypair::generate()?;

    // Wrong token: PSK mismatch, desktop drops the handshake.
    let mut wrong = desktop.qr(0)?;
    wrong.token[0] ^= 0xFF;
    let server = desktop.serve_one(1);
    assert!(pair_as_phone(connect(wrong.addr())?, &phone, &wrong, "p").is_err());
    assert!(matches!(join(server)?, Err(RelayError::Noise(_))));
    assert_eq!(desktop.counters.get(DropReason::Handshake), 1);

    // Desktop key mismatch: phone aborts before sending its static key.
    let mut spoof = desktop.qr(0)?;
    spoof.desktop_pk = StaticKeypair::generate()?.public();
    let server = desktop.serve_one(1);
    assert!(matches!(
        pair_as_phone(connect(spoof.addr())?, &phone, &spoof, "p"),
        Err(RelayError::DesktopKeyMismatch)
    ));
    assert!(join(server)?.is_err());
    assert!(desktop.pins.list()?.is_empty());

    // Expired token.
    let qr = desktop.qr(0)?;
    let server = desktop.serve_one(TOKEN_TTL_MS);
    assert!(pair_as_phone(connect(qr.addr())?, &phone, &qr, "p").is_err());
    assert!(matches!(join(server)?, Err(RelayError::TokenExpired)));

    // Single use: second pairing with the same QR fails.
    let qr = desktop.qr(0)?;
    let server = desktop.serve_one(1);
    drop(pair_as_phone(connect(qr.addr())?, &phone, &qr, "p")?);
    join(server)??;
    let other = StaticKeypair::generate()?;
    let server = desktop.serve_one(2);
    assert!(pair_as_phone(connect(qr.addr())?, &other, &qr, "p2").is_err());
    assert!(matches!(join(server)?, Err(RelayError::TokenExpired)));
    assert!(!desktop.pins.is_pinned(&other.public())?);
    assert_eq!(desktop.counters.get(DropReason::TokenExpired), 2);
    Ok(())
}

#[test]
fn spec_018_r5_unpaired_and_revoked_reconnects_are_refused() -> R<()> {
    let desktop = Desktop::new()?;
    let stranger = StaticKeypair::generate()?;
    let pk = desktop.keypair.public();
    let addr = desktop.addr()?;

    let server = desktop.serve_one(1);
    let attempt = reconnect_as_phone(connect(addr)?, &stranger, &pk);
    assert!(attempt.is_err(), "desktop closes before replying");
    assert!(matches!(join(server)?, Err(RelayError::Unpaired)));

    let phone = StaticKeypair::generate()?;
    let qr = desktop.qr(0)?;
    let server = desktop.serve_one(1);
    drop(pair_as_phone(connect(addr)?, &phone, &qr, "p")?);
    join(server)??;
    assert!(desktop.pins.revoke(&phone.public())?);
    let server = desktop.serve_one(2);
    assert!(reconnect_as_phone(connect(addr)?, &phone, &pk).is_err());
    assert!(matches!(join(server)?, Err(RelayError::Unpaired)));
    assert_eq!(desktop.counters.get(DropReason::Unpaired), 2);

    // Unknown mode byte.
    let server = desktop.serve_one(3);
    connect(addr)?.write_all(&[9])?;
    assert!(matches!(join(server)?, Err(RelayError::UnknownMode(9))));
    Ok(())
}

/// Records every byte the phone writes so a frame can be replayed on the raw socket.
struct Tap {
    inner: TcpStream,
    log: Arc<Mutex<Vec<u8>>>,
}

impl Read for Tap {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.inner.read(buf)
    }
}

impl Write for Tap {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let n = self.inner.write(buf)?;
        if let Ok(mut log) = self.log.lock() {
            log.extend_from_slice(&buf[..n]);
        }
        Ok(n)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush()
    }
}

#[test]
fn spec_018_r5_replayed_frame_closes_session_and_is_counted() -> R<()> {
    let desktop = Desktop::new()?;
    let phone = StaticKeypair::generate()?;
    let qr = desktop.qr(0)?;
    let server = desktop.serve_one(1);
    drop(pair_as_phone(connect(qr.addr())?, &phone, &qr, "p")?);
    join(server)??;

    let server = desktop.serve_one(2);
    let raw = connect(qr.addr())?;
    let mut replay = raw.try_clone()?;
    let log = Arc::new(Mutex::new(Vec::new()));
    let mut session = reconnect_as_phone(
        Tap {
            inner: raw,
            log: Arc::clone(&log),
        },
        &phone,
        &qr.desktop_pk,
    )?;
    let before = log.lock().map_err(|_| "poisoned")?.len();
    send_item(&mut session, &text("a", ItemKind::Text, "once"))?;
    let frame = log.lock().map_err(|_| "poisoned")?[before..].to_vec();
    replay.write_all(&frame)?;
    assert!(matches!(join(server)?, Err(RelayError::Aead)));
    assert_eq!(desktop.counters.get(DropReason::Aead), 1);
    let desk = desktop.desk.lock().map_err(|_| "poisoned")?;
    assert_eq!(desk.items.len(), 1, "replay delivered nothing");
    Ok(())
}

#[test]
fn spec_018_r5_invalid_items_are_rejected_before_and_after_the_wire() -> R<()> {
    let desktop = Desktop::new()?;
    let phone = StaticKeypair::generate()?;
    let qr = desktop.qr(0)?;
    let server = desktop.serve_one(1);
    let mut session = pair_as_phone(connect(qr.addr())?, &phone, &qr, "p")?;
    let bad = text("u", ItemKind::Url, "file:///etc/passwd");
    assert!(matches!(
        send_item(&mut session, &bad),
        Err(RelayError::Invalid("url_scheme"))
    ));
    // A non-conforming sender bypassing local validation is rejected by the desktop.
    session.send(&RelayMessage::Item(bad))?;
    assert_eq!(
        session.recv()?,
        Some(RelayMessage::Reject {
            id: "u".into(),
            reason: "url_scheme".into()
        })
    );
    let echo = vec![ClipEntry {
        id: "d".into(),
        text: "x".into(),
        origin: ClipOrigin::Desktop,
        captured_at_ms: 1,
    }];
    session.send(&RelayMessage::Clips { entries: echo })?;
    assert_eq!(
        session.recv()?,
        Some(RelayMessage::Reject {
            id: String::new(),
            reason: "clip_origin".into()
        })
    );
    drop(session);
    join(server)??;
    assert_eq!(desktop.counters.get(DropReason::Invalid), 2);
    assert!(desktop
        .desk
        .lock()
        .map_err(|_| "poisoned")?
        .items
        .is_empty());
    Ok(())
}

#[test]
fn spec_018_r11_clipboard_history_converges_both_ways_without_echo() -> R<()> {
    let desktop = Desktop::new()?;
    {
        let mut desk = desktop.desk.lock().map_err(|_| "poisoned")?;
        desk.history.insert(ClipEntry {
            id: "d1".into(),
            text: "desk copy".into(),
            origin: ClipOrigin::Desktop,
            captured_at_ms: 10,
        });
        desk.history.insert(ClipEntry {
            id: "d2".into(),
            text: "shared".into(),
            origin: ClipOrigin::Desktop,
            captured_at_ms: 30,
        });
    }
    let phone = StaticKeypair::generate()?;
    let qr = desktop.qr(0)?;
    let server = desktop.serve_one(1);
    let mut session = pair_as_phone(connect(qr.addr())?, &phone, &qr, "p")?;
    let mut mine = ClipHistory::default();
    mine.insert(ClipEntry {
        id: "m1".into(),
        text: "phone copy".into(),
        origin: ClipOrigin::Mobile,
        captured_at_ms: 20,
    });
    mine.insert(ClipEntry {
        id: "m2".into(),
        text: "shared".into(),
        origin: ClipOrigin::Mobile,
        captured_at_ms: 5,
    });
    assert_eq!(
        sync_clips(&mut session, &mut mine, ClipOrigin::Mobile)?,
        1,
        "d1 new; d2 loses to earlier m2"
    );
    assert_eq!(
        sync_clips(&mut session, &mut mine, ClipOrigin::Mobile)?,
        0,
        "idempotent"
    );
    drop(session);
    join(server)??;
    let desk = desktop.desk.lock().map_err(|_| "poisoned")?;
    let ids = |h: &ClipHistory| h.entries().into_iter().map(|e| e.id).collect::<Vec<_>>();
    assert_eq!(ids(&mine), ["m1", "d1", "m2"]);
    assert_eq!(ids(&desk.history), ids(&mine), "both sides converge");
    Ok(())
}

#[test]
fn spec_018_r5_bind_policy_refuses_unspecified_and_public_addresses() -> R<()> {
    for ok in [
        "127.0.0.1",
        "10.1.2.3",
        "172.16.0.1",
        "172.31.255.255",
        "192.168.0.10",
        "169.254.1.1",
        "::1",
        "fd00::1",
        "fe80::1",
    ] {
        assert!(is_private_bind(ok.parse()?), "{ok}");
    }
    for bad in [
        "0.0.0.0",
        "::",
        "8.8.8.8",
        "172.32.0.1",
        "100.64.0.1",
        "2001:db8::1",
        "::ffff:192.168.0.1",
        "224.0.0.251",
    ] {
        assert!(!is_private_bind(bad.parse()?), "{bad}");
    }
    assert!(matches!(
        bind_private("0.0.0.0:0".parse()?),
        Err(RelayError::BindNotPrivate(_))
    ));
    Ok(())
}

#[test]
fn spec_018_r5_source_tool_rules_match_aitools_core() {
    for id in [
        "app.tbox.scan",
        "app.tbox.json-jwt",
        "app.tbox.a1-b2",
        "app.tbox.",
        "app.tbox.-x",
        "app.tbox.x--y",
        "app.tbox.X",
        "app.tbox.x_y",
        "com.tbox.scan",
        &format!("app.tbox.{}", "a".repeat(65)),
    ] {
        assert_eq!(
            validate_mobile_tool_id(id).is_ok(),
            aitools_core::validate_mobile_tool_id(id).is_ok(),
            "{id}"
        );
    }
}
