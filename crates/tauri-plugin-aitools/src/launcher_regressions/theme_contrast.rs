//! Source boundary for the translucent-launcher contrast contract.

#[test]
fn spec_017_r4_translucent_launcher_text_uses_safe_tokens() {
    let global = include_str!("../../../../packages/renderer-svelte/src/styles/global.css");
    let contrast =
        include_str!("../../../../packages/renderer-svelte/src/styles/launcher-contrast.css");
    let app = include_str!("../../../../packages/renderer-svelte/src/App.svelte");
    assert!(global.contains("@import \"./launcher-contrast.css\";"));
    for selector in [
        ".placeholder-text",
        ".tab-target-hint",
        ".expand-btn-text",
        ".meta",
    ] {
        assert!(contrast.contains(selector), "missing {selector}");
    }
    for selector in [".item-title", ".app-name", ".push-title", ".item-subtitle"] {
        assert!(contrast.contains(selector), "missing {selector}");
    }
    assert!(contrast.contains("color: var(--text-secondary)"));
    assert!(contrast.contains("color: var(--highlight-selected)"));
    assert!(app.contains("background: var(--bg-primary)"));
}
