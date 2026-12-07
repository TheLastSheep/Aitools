use aitools_ai::launcher::LauncherHit;
use aitools_core::{matcher::FeatureSearchIndex, models::FeatureEntry};
use serde_json::{json, Value};

fn feature(code: &str, label: &str, cmds: Value) -> FeatureEntry {
    serde_json::from_value(json!({
        "code": code,
        "plugin_id": "ocr-new",
        "plugin_name": "OCR 翻译",
        "label": label,
        "icon": "logo.png",
        "explain": "图片文字识别",
        "cmds": cmds,
        "main_push": false,
        "priority": 0
    }))
    .unwrap()
}

#[test]
fn spec_005_r4b_image_hits_use_the_typed_command_label() {
    let index = FeatureSearchIndex::build(&[
        feature(
            "ocr",
            "OCR",
            json!([
                "OCR",
                { "type": "files", "label": "文件 OCR" },
                { "type": "img", "label": " " },
                { "type": "img", "label": "OCR 文字识别" },
                { "type": "img", "label": "另一个图片别名" }
            ]),
        ),
        feature("fallback", "图片工具", json!([{ "type": "img" }])),
        feature("settings", "OCR 设置", json!(["OCR 设置"])),
    ]);

    let image_hits: Vec<_> = index
        .search_image_content()
        .into_iter()
        .map(|result| LauncherHit::from_match_with_index(result, &index))
        .collect();
    assert_eq!(image_hits.len(), 2);
    let ocr = image_hits
        .iter()
        .find(|hit| hit.feature_code == "ocr")
        .unwrap();
    assert_eq!(ocr.label, "OCR 文字识别");
    assert_eq!(ocr.plugin_id, "ocr-new");
    assert_eq!(ocr.plugin_name, "OCR 翻译");
    assert_eq!(ocr.explain, "图片文字识别");
    assert_eq!(ocr.icon.as_deref(), Some("logo.png"));
    assert_eq!(ocr.match_type, "img");
    let fallback = image_hits
        .iter()
        .find(|hit| hit.feature_code == "fallback")
        .unwrap();
    assert_eq!(fallback.label, "图片工具");

    let ordinary = index
        .search("OCR")
        .into_iter()
        .find(|result| result.feature_code == "ocr")
        .unwrap();
    assert_eq!(
        LauncherHit::from_match_with_index(ordinary, &index).label,
        "OCR"
    );
}
