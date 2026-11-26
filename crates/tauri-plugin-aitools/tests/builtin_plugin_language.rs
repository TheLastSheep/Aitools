//! These copies must stay within each plugin's isolated asset mount.

#[test]
fn spec_017_r5a_builtin_html_defaults_to_chinese_and_shares_language_runtime() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../plugins/builtin");
    let runtime = std::fs::read(root.join("../shared/plugin-language.js")).unwrap();
    let names = [
        "clipboard-history",
        "dev-docs-reference",
        "snipaste-legacy",
        "terminal-launchpad",
        "todo-legacy",
        "translation",
    ];
    for name in names {
        let plugin = root.join(name);
        let html = std::fs::read_to_string(plugin.join("index.html")).unwrap();
        assert!(html.contains(r#"<html lang="zh-CN">"#), "{name}");
        assert!(
            html.contains("data-language-toggle") && html.contains("data-en-aria-label"),
            "{name}"
        );
        assert!(
            html.find(r#"src="./plugin-language.js""#).unwrap()
                < html.find(r#"src="./main.js""#).unwrap(),
            "{name}"
        );
        assert_eq!(
            std::fs::read(plugin.join("plugin-language.js")).unwrap(),
            runtime,
            "{name}"
        );
    }
}
