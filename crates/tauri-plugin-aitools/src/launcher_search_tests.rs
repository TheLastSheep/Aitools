//! Search regressions against an actual prebuilt plugin index.
use crate::{plugin_launch::LaunchRequest, AitoolsState, LaunchResult};
use aitools_ai::launcher::LauncherDecision;

fn assert_no_stale(decision: LauncherDecision, name: &str) {
    let LauncherDecision::DeterministicResults {
        matches,
        top_confidence,
        ..
    } = decision
    else {
        panic!("unexpected promotion")
    };
    assert!(
        matches.iter().all(|hit| hit.plugin_id != "stale"),
        "{name}: stale hit survived"
    );
    assert_eq!(
        top_confidence,
        matches.first().map_or(0.0, |hit| hit.confidence)
    );
}

fn pasted_text_fixture() -> (tempfile::TempDir, AitoolsState) {
    let dir = tempfile::tempdir().unwrap();
    let plugin = dir.path().join("text-fixture");
    std::fs::create_dir(&plugin).unwrap();
    std::fs::write(
        plugin.join("plugin.json"),
        r#"{
          "name": "text-fixture", "version": "1", "preload": "preload.js",
          "features": [
            {"code": "inspect", "cmds": [
              "Fixture alias",
              {"type":"regex","match":"/^OTHER$/","label":"Other code"},
              {"type":"over","maxLength":32,"label":"Inspect note"},
              {"type":"regex","match":"/^  FIXTURE [A-Z]{2}\\n  $/","label":"Inspect code"},
              {"type":"regex","match":"/^  FIXTURE [A-Z]{2}\\n  $/","label":"Archive code"},
              {"type":"over","maxLength":32,"label":"Save note"},
              {"type":"regex","match":"/^BLANK$/","label":"  "}
            ]},
            {"code": "literal", "cmds": ["  FIXTURE AB\n  "]}
          ]
        }"#,
    )
    .unwrap();
    std::fs::write(
        plugin.join("preload.js"),
        r#"window.exports={inspect:{mode:'list',args:{enter(action,push){
            push([{title:action.type,payload:action.payload}]);
        }}}};"#,
    )
    .unwrap();
    let state = AitoolsState::open(dir.path().join("db"), None, &[]).unwrap();
    assert_eq!(
        state
            .sessions
            .sync_plugins_directory(&plugin)
            .indexed_plugins,
        1
    );
    (dir, state)
}

#[test]
fn spec_017_r3i_host_search_returns_projection_after_ranking() {
    let (dir, state) = pasted_text_fixture();
    let query = "Fixture alias";
    let decision = state
        .sessions
        .search_launcher_text(query, false, false)
        .unwrap();
    let json = serde_json::to_value(&decision).unwrap();
    let result = &json["deterministic_results"];
    assert_eq!(result["view"]["query"], query);
    assert!(!result["matches"].as_array().unwrap().is_empty());
    for key in [
        "best_search_results",
        "best_matches",
        "recommendations",
        "list",
    ] {
        for index in result["view"][key].as_array().unwrap() {
            assert!(index.as_u64().unwrap() < result["matches"].as_array().unwrap().len() as u64);
        }
    }
    // Availability filtering must happen before view indices are computed.
    std::fs::remove_file(dir.path().join("text-fixture/plugin.json")).unwrap();
    let missing = state
        .sessions
        .search_launcher_text(query, false, false)
        .unwrap();
    let missing = serde_json::to_value(missing).unwrap();
    assert_eq!(
        missing["deterministic_results"]["matches"],
        serde_json::json!([])
    );
    assert_eq!(
        missing["deterministic_results"]["view"]["list"],
        serde_json::json!([])
    );
    // Attachment secondary filtering remains local; it must not consume this projection.
    let attachment = state.sessions.search_launcher_pasted_text("note").unwrap();
    assert!(serde_json::to_value(attachment).unwrap()["deterministic_results"]["view"].is_null());
}

#[test]
fn spec_005_r4d_pasted_text_search_uses_the_matched_rule() {
    let (_dir, state) = pasted_text_fixture();
    for (text, kind, label) in [
        ("  FIXTURE AB\n  ", "regex", "Inspect code"),
        ("  an ordinary\nnote  ", "over", "Inspect note"),
        ("BLANK", "regex", "Fixture alias"),
    ] {
        let LauncherDecision::DeterministicResults { matches, .. } =
            state.sessions.search_launcher_pasted_text(text).unwrap()
        else {
            panic!("fixed-text search must be deterministic");
        };
        let hit = matches
            .iter()
            .find(|hit| hit.feature_code == "inspect")
            .unwrap();
        assert_eq!(hit.label, label);
        assert_eq!(hit.match_type, kind);
        assert!(matches.iter().all(|hit| hit.feature_code == "inspect"));
    }
    let LauncherDecision::DeterministicResults { matches, .. } = state
        .sessions
        .search_launcher_pasted_text(
            "@ a very long raw clipboard input, above the matched text length",
        )
        .unwrap()
    else {
        panic!("no matches must remain deterministic");
    };
    assert!(matches.is_empty());
}

#[test]
fn spec_005_r4e_pasted_text_keeps_every_matching_rule() {
    let (_dir, state) = pasted_text_fixture();
    let LauncherDecision::DeterministicResults { matches, .. } = state
        .sessions
        .search_launcher_pasted_text("  FIXTURE AB\n  ")
        .unwrap()
    else {
        panic!("fixed-text search must be deterministic");
    };
    let results: Vec<_> = matches
        .iter()
        .map(|hit| (hit.label.as_str(), hit.match_type.as_str()))
        .collect();
    assert_eq!(
        results,
        [
            ("Inspect code", "regex"),
            ("Archive code", "regex"),
            ("Inspect note", "over"),
            ("Save note", "over"),
        ]
    );
}

#[test]
fn spec_016_r2f_pasted_text_launch_revalidates_the_action_type() {
    let (_dir, state) = pasted_text_fixture();
    let launch = |text| {
        state.sessions.launch_pasted_text(
            LaunchRequest {
                feature_code: "inspect",
                plugin_id: "text-fixture",
                query: text,
                kind: None,
                trace_id: Some("paste-test"),
                file_paths: None,
                image_data_url: None,
                cmd_type: None,
            },
            None,
            None,
        )
    };
    for (text, kind) in [
        ("  an ordinary\nnote  ", "over"),
        ("  FIXTURE AB\n  ", "regex"),
    ] {
        let LaunchResult::ListMode { items, .. } = launch(text).unwrap() else {
            panic!("the pasted text should enter the fixture QuickJS list");
        };
        assert_eq!(items[0].title, kind);
        assert_eq!(items[0].payload, text);
    }
    assert!(launch("this text is too long to match either fixed-text rule").is_err());
}

#[test]
fn spec_016_r2g_pasted_text_launch_uses_the_selected_rule() {
    let (_dir, state) = pasted_text_fixture();
    let text = "  FIXTURE AB\n  ";
    let LauncherDecision::DeterministicResults { matches, .. } =
        state.sessions.search_launcher_pasted_text(text).unwrap()
    else {
        panic!("fixed-text search must be deterministic");
    };
    let reference = |label| {
        matches
            .iter()
            .find(|hit| hit.label == label)
            .expect("the matched label must remain selectable")
            .text_rule
            .expect("the launcher needs a rule reference")
    };
    let launch = |feature_code, query, rule| {
        state.sessions.launch_pasted_text(
            LaunchRequest {
                feature_code,
                plugin_id: "text-fixture",
                query,
                kind: None,
                trace_id: Some("paste-rule-test"),
                file_paths: None,
                image_data_url: None,
                cmd_type: None,
            },
            Some(rule),
            None,
        )
    };
    let over = reference("Save note");
    let regex = reference("Archive code");
    for (rule, action_type) in [(over, "over"), (regex, "regex")] {
        let LaunchResult::ListMode { items, .. } = launch("inspect", text, rule).unwrap() else {
            panic!("the chosen rule should enter the QuickJS fixture");
        };
        assert_eq!(items[0].title, action_type);
        assert_eq!(items[0].payload, text);
    }

    assert!(launch("inspect", "OTHER", regex).is_err());
    assert!(launch("literal", text, over).is_err());
    state.sessions.rebuild_search_index().unwrap();
    assert!(launch("inspect", text, over).is_err());
}

#[test]
fn spec_005_r4f_attachment_hits_use_matched_label_pinyin() {
    let dir = tempfile::tempdir().unwrap();
    let plugin = dir.path().join("pinyin-fixture");
    std::fs::create_dir(&plugin).unwrap();
    std::fs::write(
        plugin.join("plugin.json"),
        r#"{
            "name":"pinyin-fixture", "version":"1", "features":[
                {"code":"inspect", "cmds":[
                    "工具别名",
                    {"type":"regex", "match":"/^FIXTURE$/", "label":"OCR 文字识别"},
                    {"type":"files", "fileType":"file", "extensions":["txt"], "label":"文档转换"},
                    {"type":"img", "label":"截图识别"}
                ]},
                {"code":"note", "cmds":["保存便签", {"type":"over", "maxLength":16}]},
                {"code":"image-help", "cmds":[{"type":"img", "label":"Image helper"}]}
            ]
        }"#,
    )
    .unwrap();
    let file = dir.path().join("document.txt");
    std::fs::write(&file, "document").unwrap();
    let state = AitoolsState::open(dir.path().join("db"), None, &[]).unwrap();
    let sessions = &state.sessions;
    assert_eq!(sessions.sync_plugins_directory(&plugin).indexed_plugins, 1);

    let hits = |decision| {
        let LauncherDecision::DeterministicResults { matches, .. } = decision else {
            panic!("attachment search must return deterministic results");
        };
        matches
    };
    let text = hits(sessions.search_launcher_pasted_text("FIXTURE").unwrap());
    let files = hits(
        sessions
            .search_launcher_files(&[file.to_str().unwrap().into()])
            .unwrap(),
    );
    let images = hits(sessions.search_launcher_image().unwrap());
    for (matches, label, full, initials) in [
        (&text, "OCR 文字识别", "ocrwenzishibie", "ocrwzsb"),
        (&text, "保存便签", "baocunbianqian", "bcbq"),
        (&files, "文档转换", "wendangzhuanhuan", "wdzh"),
        (&images, "截图识别", "jietushibie", "jtsb"),
    ] {
        let hit = matches.iter().find(|hit| hit.label == label).unwrap();
        let wire = serde_json::to_value(hit).unwrap();
        assert_eq!(
            wire["label_pinyin"],
            serde_json::json!({"full": full, "initials": initials}),
            "{label}"
        );
    }
    let ascii = images
        .iter()
        .find(|hit| hit.label == "Image helper")
        .unwrap();
    let ordinary = hits(
        sessions
            .search_launcher_text("保存便签", false, false)
            .unwrap(),
    );
    let ordinary = ordinary
        .iter()
        .find(|hit| hit.feature_code == "note")
        .unwrap();
    for hit in [ascii, ordinary] {
        assert!(serde_json::to_value(hit)
            .unwrap()
            .get("label_pinyin")
            .is_none());
    }
}

#[test]
fn spec_015_r9_unscanned_sources_are_filtered_from_all_search_modes() {
    for damage in ["missing", "malformed"] {
        let dir = tempfile::TempDir::new().unwrap();
        let plugin = dir.path().join("stale");
        std::fs::create_dir_all(&plugin).unwrap();
        let manifest = r#"{"name":"stale","version":"1","features":[{"code":"search","cmds":["fixture-query",{"type":"files","fileType":"file","extensions":["png"],"maxLength":2},{"type":"img"}]}]}"#;
        std::fs::write(plugin.join("plugin.json"), manifest).unwrap();
        let state = AitoolsState::open(dir.path().join("db"), None, &[]).unwrap();
        assert_eq!(
            state
                .sessions
                .sync_plugins_directory(&plugin)
                .indexed_plugins,
            1
        );
        let file = dir.path().join("fixture.png");
        std::fs::write(&file, b"fixture").unwrap();
        let paths = vec![file.to_string_lossy().into_owned()];
        let has = |decision: LauncherDecision| match decision {
            LauncherDecision::DeterministicResults { matches, .. } => {
                matches.iter().any(|hit| hit.plugin_id == "stale")
            }
            _ => false,
        };
        assert!(has(state
            .sessions
            .search_launcher_text("fixture-query", false, false)
            .unwrap()));
        assert!(has(state.sessions.search_launcher_files(&paths).unwrap()));
        assert!(has(state.sessions.search_launcher_image().unwrap()));
        if damage == "missing" {
            std::fs::remove_file(plugin.join("plugin.json")).unwrap();
        } else {
            std::fs::write(plugin.join("plugin.json"), "{").unwrap();
        }
        let results = [
            (
                "text",
                state
                    .sessions
                    .search_launcher_text("fixture-query", false, false)
                    .unwrap(),
            ),
            (
                "files",
                state.sessions.search_launcher_files(&paths).unwrap(),
            ),
            ("image", state.sessions.search_launcher_image().unwrap()),
        ];
        let failures: Vec<_> = results
            .iter()
            .filter_map(|(name, result)| has(result.clone()).then_some(*name))
            .collect();
        assert!(failures.is_empty(), "unscanned stale hits: {failures:?}");
        for (name, result) in results {
            assert_no_stale(result, name);
        }
    }
}

#[test]
fn spec_015_r9_search_preserves_native_hits_and_recomputes_confidence() {
    let dir = tempfile::TempDir::new().unwrap();
    let stale = dir.path().join("stale");
    let healthy = dir.path().join("healthy");
    std::fs::create_dir_all(&stale).unwrap();
    std::fs::create_dir_all(&healthy).unwrap();
    std::fs::write(
        stale.join("plugin.json"),
        r#"{"name":"stale","version":"1","features":[{"code":"run","cmds":["fixture-query"]}]}"#,
    )
    .unwrap();
    std::fs::write(healthy.join("plugin.json"), r#"{"name":"healthy","version":"1","features":[{"code":"run","cmds":["fixture-query-longer"]}]}"#).unwrap();
    let state = AitoolsState::open(dir.path().join("db"), None, &[]).unwrap();
    state.sessions.sync_plugins_directory(&stale);
    state.sessions.sync_plugins_directory(&healthy);
    state
        .sessions
        .register_apps(vec![aitools_native::app_catalog::LauncherApp {
            name: "fixture-query helper".into(),
            path: "/fixture/app".into(),
            aliases: vec![],
            bundle_id: None,
            icon_path: None,
        }])
        .unwrap();
    let LauncherDecision::DeterministicResults {
        matches: before,
        top_confidence: before_confidence,
        ..
    } = state
        .sessions
        .search_launcher_text("fixture-query", false, false)
        .unwrap()
    else {
        panic!("unexpected promotion")
    };
    assert_eq!(before.first().unwrap().plugin_id, "stale");
    assert!(before.iter().any(|hit| hit.plugin_id == "healthy"));
    assert!(before.iter().any(|hit| hit.plugin_id == "system-apps"));
    std::fs::remove_file(stale.join("plugin.json")).unwrap();
    let LauncherDecision::DeterministicResults {
        matches,
        top_confidence,
        ..
    } = state
        .sessions
        .search_launcher_text("fixture-query", false, false)
        .unwrap()
    else {
        panic!("unexpected promotion")
    };
    assert!(matches.iter().all(|hit| hit.plugin_id != "stale"));
    assert!(matches.iter().any(|hit| hit.plugin_id == "healthy"));
    assert!(matches.iter().any(|hit| hit.plugin_id == "system-apps"));
    assert_eq!(top_confidence, matches.first().unwrap().confidence);
    assert!(
        top_confidence < before_confidence,
        "removed best result must not retain old confidence"
    );
}
