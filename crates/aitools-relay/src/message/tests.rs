use super::*;

const JPEG: [u8; 4] = [0xFF, 0xD8, 0xFF, 0xD9];

fn text_item(kind: ItemKind, text: &str) -> RelayItem {
    RelayItem::text("a1".into(), kind, text.into(), "app.tbox.scan".into(), 1)
}

fn code(item: &RelayItem) -> &'static str {
    match item.validate() {
        Ok(_) => "ok",
        Err(e) => e.reason(),
    }
}

#[test]
fn spec_018_r5_item_validation_rules() {
    assert_eq!(code(&text_item(ItemKind::Text, "hello")), "ok");
    assert_eq!(
        code(&text_item(ItemKind::Scan, "javascript:alert(1)")),
        "ok"
    );
    assert_eq!(code(&text_item(ItemKind::Url, "HTTPS://example.com")), "ok");
    assert_eq!(
        code(&text_item(ItemKind::Url, "javascript:alert(1)")),
        "url_scheme"
    );
    assert_eq!(code(&text_item(ItemKind::Url, "https://")), "url_scheme");
    assert_eq!(code(&text_item(ItemKind::Text, "  \n")), "text_missing");
    let max = "x".repeat(MAX_TEXT_BYTES);
    assert_eq!(code(&text_item(ItemKind::Text, &max)), "ok");
    assert_eq!(
        code(&text_item(ItemKind::Text, &format!("{max}x"))),
        "text_too_long"
    );

    let mut bad = text_item(ItemKind::Text, "x");
    bad.id = "has space".into();
    assert_eq!(code(&bad), "id");
    bad.id = "a".repeat(MAX_ID_BYTES + 1);
    assert_eq!(code(&bad), "id");
    let mut bad = text_item(ItemKind::Text, "x");
    bad.source_tool = "app.tbox.Scan".into();
    assert_eq!(code(&bad), "source_tool");
    let mut bad = text_item(ItemKind::Text, "x");
    bad.image = Some(RelayImage {
        mime: ImageMime::Jpeg,
        data: STANDARD.encode(JPEG),
    });
    assert_eq!(code(&bad), "unexpected_image");

    let img = |mime, bytes: &[u8]| {
        RelayItem::image("i".into(), mime, bytes, "app.tbox.image-privacy".into(), 2)
    };
    assert!(matches!(
        img(ImageMime::Jpeg, &JPEG).validate(),
        Ok(ValidatedPayload::Image { .. })
    ));
    assert_eq!(code(&img(ImageMime::Png, &JPEG)), "image_mime_mismatch");
    let mut exif = vec![0xFF, 0xD8, 0xFF, 0xE1, 0x00, 0x08];
    exif.extend_from_slice(b"Exif\0\0");
    assert_eq!(code(&img(ImageMime::Jpeg, &exif)), "image_metadata");
    let mut big = JPEG.to_vec();
    big.resize(MAX_IMAGE_BYTES + 1, 0);
    assert_eq!(code(&img(ImageMime::Jpeg, &big)), "image_too_large");
    let mut both = img(ImageMime::Jpeg, &JPEG);
    both.text = Some("x".into());
    assert_eq!(code(&both), "unexpected_text");
    let mut none = img(ImageMime::Jpeg, &JPEG);
    none.image = None;
    assert_eq!(code(&none), "image_missing");
    let mut enc = img(ImageMime::Jpeg, &JPEG);
    enc.image = Some(RelayImage {
        mime: ImageMime::Jpeg,
        data: "@@@".into(),
    });
    assert_eq!(code(&enc), "image_encoding");
}

#[test]
fn spec_018_r5_message_wire_format_rejects_unknown_types_and_fields() {
    let msg = RelayMessage::Item(text_item(ItemKind::Scan, "https://x.test"));
    let json = serde_json::to_string(&msg).unwrap_or_default();
    assert!(json.contains(r#""type":"item""#), "{json}");
    assert!(!json.contains("image"), "{json}");
    assert_eq!(serde_json::from_str::<RelayMessage>(&json).ok(), Some(msg));
    for bad in [
        r#"{"type":"nope","id":"a"}"#,
        r#"{"type":"ack","id":"a","extra":1}"#,
        r#"{"type":"item","id":"a","kind":"text","text":"x","source_tool":"app.tbox.ocr","captured_at_ms":1,"x":0}"#,
        r#"{"type":"item","id":"a","kind":"video","source_tool":"app.tbox.ocr","captured_at_ms":1}"#,
        r#"{"type":"clips","entries":[{"id":"a","text":"x","origin":"cloud","captured_at_ms":1}]}"#,
    ] {
        assert!(serde_json::from_str::<RelayMessage>(bad).is_err(), "{bad}");
    }
}

#[test]
fn spec_018_r11_clip_batch_validation() {
    let entry = |origin| ClipEntry {
        id: "c1".into(),
        text: "hi".into(),
        origin,
        captured_at_ms: 1,
    };
    assert!(validate_clip_batch(&[entry(ClipOrigin::Mobile)], ClipOrigin::Mobile).is_ok());
    let err = validate_clip_batch(&[entry(ClipOrigin::Desktop)], ClipOrigin::Mobile);
    assert_eq!(err.map_err(|e| e.reason()).err(), Some("clip_origin"));
    let many = vec![entry(ClipOrigin::Mobile); MAX_CLIP_BATCH + 1];
    let err = validate_clip_batch(&many, ClipOrigin::Mobile);
    assert_eq!(err.map_err(|e| e.reason()).err(), Some("clip_batch"));
    let id = fresh_id().unwrap_or_default();
    assert_eq!(id.len(), 32);
    assert_ne!(Some(id), fresh_id().ok());
}
