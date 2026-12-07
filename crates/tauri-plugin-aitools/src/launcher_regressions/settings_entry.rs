//! Source contracts for embedded launcher settings entry and `mainPush` UI parity (`SPEC-017-R3g`).

#[test]
fn spec_017_r3g_settings_entry_wires_shortcut_avatar_and_escape() {
    let settings_lib =
        include_str!("../../../../packages/renderer-svelte/src/lib/launcherSettings.ts");
    let settings_panel =
        include_str!("../../../../packages/renderer-svelte/src/components/SettingsPanel.svelte");
    let store = include_str!("../../../../packages/renderer-svelte/src/stores/launcher.svelte.ts");
    let app = include_str!("../../../../packages/renderer-svelte/src/App.svelte");

    assert!(settings_lib.contains("export function isSettingsShortcut("));
    assert!(settings_lib.contains("e.isComposing || e.keyCode === 229"));
    assert!(settings_lib.contains("export function launcherShortcuts("));

    for needle in [
        "themeOptions",
        "viewOptions",
        "onSyncPlugins",
        "onOpenDsh",
        "shortcuts",
    ] {
        assert!(
            settings_panel.contains(needle),
            "SettingsPanel.svelte missing {needle}"
        );
    }

    assert!(store.contains("let settingsOpen = $state(false);"));
    assert!(store.contains("function toggleSettings()"));
    let (_, esc_fn) = store.split_once("async function handleEscape()").unwrap();
    let esc_settings = esc_fn.find("if (settingsOpen)").unwrap();
    let esc_hide = esc_fn.find("await hideMainWindow()").unwrap();
    assert!(
        esc_settings < esc_hide,
        "Escape must close SettingsPanel before hiding main window"
    );

    let (_, query_fn) = store.split_once("async function onQueryChange(").unwrap();
    let query_head = query_fn.split("refreshMainPush()").next().unwrap();
    assert!(
        query_head.contains("settingsOpen = false"),
        "onQueryChange must close settingsOpen"
    );

    let (_, wake_cb) = store
        .split_once("channel.onmessage = (payload) =>")
        .unwrap();
    let wake_end = wake_cb
        .split("await invoke(\"register_wake_channel\"")
        .next()
        .unwrap();
    assert!(
        wake_end.contains("settingsOpen = false"),
        "wake payload handler must close settingsOpen"
    );

    assert!(app.contains("import SettingsPanel from \"./components/SettingsPanel.svelte\";"));
    assert!(app.contains("<SettingsPanel"));
    assert!(app.contains("isSettingsShortcut(e)"));
    assert!(app.contains("store.toggleSettings()"));
    assert!(app.contains("resolveActiveSearchOptionId("));

    let (_, keydown_fn) = app
        .split_once("function handleKeydown(e: KeyboardEvent)")
        .unwrap();
    let keydown_body = keydown_fn.split("function hasFileTransfer").next().unwrap();
    let settings_guard = keydown_body.find("if (store.settingsOpen)").unwrap();
    let grid_move = keydown_body.find("store.moveGridSelection(").unwrap();
    let grid_activate = keydown_body.find("activateSelectedGridItem()").unwrap();
    let tab_agent = keydown_body.find("store.promoteToAgent()").unwrap();
    assert!(
        settings_guard < grid_move && settings_guard < grid_activate && settings_guard < tab_agent,
        "settingsOpen guard must precede hidden search grid navigation"
    );

    let (_, push_content_css) = app.split_once(".push-content {").unwrap();
    let push_content_block = push_content_css.split('}').next().unwrap();
    assert!(
        push_content_block.contains("flex-direction: column;"),
        ".push-content must stack title and subtitle vertically"
    );

    let (_, main_push_tpl) = app.split_once("store.mainPushGroups as group").unwrap();
    let main_push_end = main_push_tpl
        .split("else if !store.searchLoading")
        .next()
        .unwrap();
    assert!(
        main_push_end.contains("class=\"section-icon\""),
        "mainPush group header must render its plugin icon"
    );
}

#[test]
fn spec_017_r3g_settings_radios_use_native_group_semantics() {
    let settings_panel =
        include_str!("../../../../packages/renderer-svelte/src/components/SettingsPanel.svelte");

    for (group_name, checked, on_change) in [
        (
            "settings-theme",
            "checked={themePreference === opt.value}",
            "onchange={() => onChangeTheme(opt.value)}",
        ),
        (
            "settings-search-view",
            "checked={searchViewMode === opt.value}",
            "onchange={() => onChangeSearchViewMode(opt.value)}",
        ),
    ] {
        let group_name = format!("name=\"{group_name}\"");
        assert_eq!(
            settings_panel.matches(&group_name).count(),
            1,
            "each radio group must declare one shared name"
        );
        let group_position = settings_panel
            .find(&group_name)
            .expect("native radio group name must exist");
        let label_start = settings_panel[..group_position]
            .rfind("<label")
            .expect("native radio must be wrapped by a label");
        let label_end = group_position
            + settings_panel[group_position..]
                .find("</label>")
                .expect("native radio label must close")
            + "</label>".len();
        let labeled_radio = &settings_panel[label_start..label_end];
        for needle in ["<input", "type=\"radio\"", checked, on_change] {
            assert!(
                labeled_radio.contains(needle),
                "native radio label missing {needle}"
            );
        }
    }

    assert!(
        !settings_panel.contains("role=\"radio\""),
        "settings radios must use native inputs instead of simulated radio roles"
    );
    assert!(settings_panel.contains(".segment:focus-within"));
}
