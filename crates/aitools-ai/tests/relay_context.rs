//! `SPEC-018-R5.6` / `R11` desktop mapping, exercised end to end over loopback TCP (fixture).

use std::net::TcpStream;
use std::thread;

use aitools_ai::relay_context::{relay_item_to_envelope, RelayInbox, RELAY_APP_NAME};
use aitools_relay::*;

type R<T> = std::result::Result<T, Box<dyn std::error::Error>>;

const PNG: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];

#[test]
fn spec_018_r5_maps_text_and_image_items_to_context_envelopes() -> R<()> {
    let dir = tempfile::tempdir()?;
    let scratch = dir.path().join("session-1");
    let text = RelayItem::text(
        "t".into(),
        ItemKind::Url,
        "https://example.com".into(),
        "app.tbox.scan".into(),
        42,
    );
    let env = relay_item_to_envelope(&text, text.validate()?, &scratch)?;
    assert_eq!(env.app_name.as_deref(), Some(RELAY_APP_NAME));
    assert_eq!(env.bundle_id.as_deref(), Some("app.tbox.scan"));
    assert_eq!(env.selected_text.as_deref(), Some("https://example.com"));
    assert_eq!(env.primary_text(), Some("https://example.com"));
    assert_eq!(env.captured_at_ms, Some(42));
    assert!(env.image_handle.is_none() && env.clipboard_preview.is_none());
    assert_eq!(env.trace_id.len(), 32);

    let img = RelayItem::image(
        "i".into(),
        ImageMime::Png,
        &PNG,
        "app.tbox.image-privacy".into(),
        7,
    );
    let env2 = relay_item_to_envelope(&img, img.validate()?, &scratch)?;
    assert_ne!(env2.trace_id, env.trace_id, "fresh trace id per item");
    let handle = env2.image_handle.ok_or("no image handle")?;
    assert!(handle.starts_with(scratch.to_string_lossy().as_ref()) && handle.ends_with(".png"));
    assert_eq!(std::fs::read(&handle)?, PNG);
    assert!(env2.selected_text.is_none());
    Ok(())
}

#[test]
fn spec_018_r5_inbox_receives_items_and_syncs_clips_over_loopback() -> R<()> {
    let dir = tempfile::tempdir()?;
    let listener = bind_private("127.0.0.1:0".parse()?)?;
    let addr = listener.local_addr()?;
    let desk_key = StaticKeypair::generate()?;
    let authority = PairingAuthority::new();
    let qr = PairingPayload {
        host: addr.ip(),
        port: addr.port(),
        desktop_pk: desk_key.public(),
        token: authority.issue(0)?,
    };
    let mut inbox = RelayInbox::new(dir.path(), ClipHistory::default());
    assert!(inbox.record_local_clip(ClipEntry {
        id: "d".into(),
        text: "from desk".into(),
        origin: ClipOrigin::Desktop,
        captured_at_ms: 9
    }));
    assert!(!inbox.record_local_clip(ClipEntry {
        id: "x".into(),
        text: "spoof".into(),
        origin: ClipOrigin::Mobile,
        captured_at_ms: 9
    }));

    let server = thread::spawn(move || -> Result<RelayInbox> {
        let (stream, _) = listener.accept()?;
        let pins = MemoryPinStore::default();
        let counters = RelayCounters::default();
        let ctx = AcceptContext {
            keypair: &desk_key,
            pins: &pins,
            authority: &authority,
            counters: &counters,
            now_ms: 1,
        };
        let mut accepted = accept(stream, &ctx)?;
        serve_session(&mut accepted.session, &accepted.peer, &mut inbox, &counters)?;
        Ok(inbox)
    });

    let phone = StaticKeypair::generate()?;
    let mut session = pair_as_phone(TcpStream::connect(addr)?, &phone, &qr, "emulator")?;
    send_item(
        &mut session,
        &RelayItem::text(
            "o".into(),
            ItemKind::Text,
            "OCR 文本".into(),
            "app.tbox.ocr".into(),
            3,
        ),
    )?;
    let mut mine = ClipHistory::default();
    mine.insert(ClipEntry {
        id: "m".into(),
        text: "from phone".into(),
        origin: ClipOrigin::Mobile,
        captured_at_ms: 5,
    });
    assert_eq!(sync_clips(&mut session, &mut mine, ClipOrigin::Mobile)?, 1);
    drop(session);

    let mut inbox = server.join().map_err(|_| "server panicked")??;
    let envs = inbox.drain_envelopes();
    assert_eq!(envs.len(), 1);
    assert_eq!(envs[0].selected_text.as_deref(), Some("OCR 文本"));
    assert_eq!(envs[0].bundle_id.as_deref(), Some("app.tbox.ocr"));
    let ids: Vec<_> = inbox
        .history()
        .entries()
        .into_iter()
        .map(|e| e.id)
        .collect();
    assert_eq!(ids, ["d", "m"]);
    assert!(inbox.drain_envelopes().is_empty());
    Ok(())
}
