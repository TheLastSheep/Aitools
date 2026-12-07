use aitools_ai::{launcher::LauncherHit, launcher_view::project_search_view};
use serde_json::Value;

#[test]
fn spec_017_r3i_matches_shared_renderer_fixtures() {
    let data: Value = serde_json::from_str(include_str!("launcher_view_cases.json")).unwrap();
    let hits: Vec<_> = data["hits"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| {
            let mut hit = LauncherHit::new(
                row[1].as_str().unwrap(),
                row[0].as_str().unwrap(),
                row[2].as_str().unwrap(),
                row[4].as_i64().unwrap() as i32,
                row[6].as_str().unwrap(),
            );
            hit.kind = row[3].as_str().map(str::to_owned);
            hit.use_count = row[5].as_u64();
            hit.target_path = row[7].as_str().map(str::to_owned);
            hit
        })
        .collect();
    for case in data["queries"].as_array().unwrap() {
        let view =
            serde_json::to_value(project_search_view(&hits, case["query"].as_str().unwrap()))
                .unwrap();
        assert_eq!(view["query"], case["query"]);
        assert_eq!(view["list"], case["list"], "{case}");
        for key in ["best_search_results", "best_matches", "recommendations"] {
            assert_eq!(view[key], data["partitions"][key], "{key}");
        }
    }
}

#[test]
fn spec_017_r3i_empty_unicode_and_identity_preservation() {
    let hits = vec![
        LauncherHit::new("fallback", "one", "", 3, "files"),
        LauncherHit::new("ocr", "one", "文档转换", 2, "img"),
        LauncherHit::new("ocr", "two", "文档转换副本", 1, "regex"),
    ];
    assert_eq!(project_search_view(&hits, "文档转换").list, vec![1, 2, 0]);
    assert_eq!(project_search_view(&hits, "FALLBACK").list, vec![0, 1, 2]);
    assert_eq!(project_search_view(&hits, "").best_matches, vec![0, 1, 2]);
    assert!(project_search_view(&[], "anything").list.is_empty());
    // The projection borrows and never rewrites labels, IDs or action metadata.
    assert_eq!(hits[1].label, "文档转换");
    assert_eq!(hits[2].plugin_id, "two");
}
