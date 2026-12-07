use std::{fs, path::Path};

use aitools_ai::launcher::LauncherDecision;
use serde_json::json;

use crate::AitoolsState;

#[test]
fn spec_005_r4c_file_hits_use_the_matching_rule_label() {
    let dir = tempfile::tempdir().unwrap();
    let plugin = dir.path().join("file-labels");
    fs::create_dir(&plugin).unwrap();
    fs::write(
        plugin.join("plugin.json"),
        json!({
            "name": "file-labels",
            "version": "1.0.0",
            "features": [{
                "code": "inspect",
                "explain": "Inspect a selection",
                "cmds": [
                    "File inspector",
                    {"type": "files", "label": "Inspect image file", "fileType": "file",
                        "extensions": ["png"], "minLength": 1, "maxLength": 1},
                    {"type": "files", "label": "Inspect text file", "fileType": "file",
                        "extensions": ["txt"], "minLength": 1, "maxLength": 1},
                    {"type": "files", "label": "Other text action", "fileType": "file",
                        "extensions": ["txt"], "minLength": 1, "maxLength": 1},
                    {"type": "files", "fileType": "directory", "minLength": 1, "maxLength": 1},
                    {"type": "files", "label": "Inspect directory", "fileType": "directory",
                        "minLength": 1, "maxLength": 1},
                    {"type": "files", "label": "Inspect file and folder", "minLength": 2, "maxLength": 2}
                ]
            }]
        })
        .to_string(),
    )
    .unwrap();

    let image = dir.path().join("fixture.PNG");
    let text = dir.path().join("fixture.txt");
    let folder = dir.path().join("fixture folder");
    fs::write(&image, b"image fixture").unwrap();
    fs::write(&text, b"text fixture").unwrap();
    fs::create_dir(&folder).unwrap();
    let state = AitoolsState::open(dir.path().join("db"), None, &[]).unwrap();
    assert_eq!(
        state
            .sessions
            .sync_plugins_directory(&plugin)
            .indexed_plugins,
        1
    );

    let path = |file: &Path| file.to_str().unwrap().to_owned();
    for (paths, label) in [
        (vec![path(&image)], "Inspect image file"),
        (vec![path(&text)], "Inspect text file"),
        (vec![path(&folder)], "File inspector"),
        (vec![path(&folder), path(&image)], "Inspect file and folder"),
    ] {
        let LauncherDecision::DeterministicResults { matches, .. } =
            state.sessions.search_launcher_files(&paths).unwrap()
        else {
            panic!("a native file selection must return deterministic matches");
        };
        assert_eq!(matches.len(), 1);
        let hit = &matches[0];
        assert_eq!(hit.label, label);
        assert_eq!(hit.plugin_id, "file-labels");
        assert_eq!(hit.feature_code, "inspect");
        assert_eq!(hit.match_type, "files");
        assert_eq!(hit.explain, "Inspect a selection");

        let action = state
            .sessions
            .file_launch_action(&hit.plugin_id, &hit.feature_code, &paths)
            .unwrap();
        assert_eq!(action["code"], "inspect");
        assert_eq!(action["type"], "files");
        assert_eq!(
            action["payload"]
                .as_array()
                .unwrap()
                .iter()
                .map(|item| item["path"].as_str().unwrap())
                .collect::<Vec<_>>(),
            paths.iter().map(String::as_str).collect::<Vec<_>>(),
        );
    }
}
