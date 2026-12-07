//! Source wiring contract; runtime behavior is exercised by the real-store IPC mock test.
#[test]
fn spec_015_r8b_main_push_selection_is_lifetime_bound() {
    let store = include_str!("../../../../packages/renderer-svelte/src/stores/launcher.svelte.ts");
    let helper = include_str!("../../../../packages/renderer-svelte/src/lib/mainPushSelection.ts");
    for name in [
        "onQueryChange",
        "setDraftQuery",
        "setPastedText",
        "setPastedFiles",
        "setPastedImage",
        "handleEscape",
        "removeChip",
    ] {
        let body = store.split_once(&format!("function {name}(")).unwrap().1;
        assert!(
            body.split("\n  }")
                .next()
                .unwrap()
                .contains("mainPushSelection.invalidate()"),
            "{name}"
        );
    }
    let wake = store
        .split_once("channel.onmessage = (payload) => {")
        .unwrap()
        .1;
    assert!(wake.starts_with("\n        mainPushSelection.invalidate();"));
    assert!(store.contains("if (mode !== next) {\n      latestImageLaunch.invalidate();\n      mainPushSelection.invalidate();"));
    assert!(store.contains("query: text, traceId: selectionTrace"));
    assert!(store.contains("acceptMainPushEntryReply(result, snapshot.isCurrent"));
    assert!(store.contains("if (snapshot && !snapshot.isCurrent()) return;"));
    assert!(helper.contains("void retire(result)"));
    assert!(store.contains("listChannel?.accept(result)"));
    assert!(helper.contains("event.trace_id === accepted.session_id"));
    assert!(helper.contains("event.plugin_id === accepted.plugin_id"));
    assert!(helper.contains("ticket === generation && shouldEnter"));
    assert!(helper.contains("if (ticket === generation) options.onError(error)"));
}
