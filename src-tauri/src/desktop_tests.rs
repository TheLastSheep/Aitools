use serde_json::Value;

#[test]
fn spec_006_r1_and_r2_capabilities_isolate_plugins() {
    let main_cap: Value =
        serde_json::from_str(include_str!("../capabilities/main-shell.json")).unwrap();
    let plugin_cap: Value =
        serde_json::from_str(include_str!("../capabilities/plugin-sandbox.json")).unwrap();

    assert_eq!(main_cap["windows"], serde_json::json!(["main", "dsh"]));
    assert_eq!(plugin_cap["webviews"], serde_json::json!(["plugin-*"]));

    let plugin_perms = plugin_cap["permissions"].as_array().unwrap();
    assert!(plugin_perms.contains(&serde_json::json!("aitools:guest-sandbox")));
    assert!(!plugin_perms.contains(&serde_json::json!("aitools:default")));
    assert!(plugin_perms.contains(&serde_json::json!("core:window:allow-close")));
    assert!(plugin_perms.contains(&serde_json::json!("core:event:default")));
    assert!(plugin_perms.contains(&serde_json::json!("dialog:default")));
    assert!(plugin_perms.contains(&serde_json::json!("notification:default")));
    assert!(plugin_perms.contains(&serde_json::json!("opener:default")));
}

#[test]
fn spec_016_r4_guest_sandbox_blocks_privileged_commands_and_enforces_labels() {
    let guest_toml =
        include_str!("../../crates/tauri-plugin-aitools/permissions/guest-sandbox.toml");
    for allowed in [
        "allow-db-get",
        "allow-db-put",
        "allow-db-remove",
        "allow-db-all-docs",
        "allow-ai-chat",
        "allow-ai-embed",
        "allow-telemetry-log",
    ] {
        assert!(guest_toml.contains(allowed), "missing {allowed}");
    }
    for forbidden in [
        "dsh",
        "run-agent-dag",
        "resolve-hitl-step",
        "submit-agent-prompt",
        "launch-item",
        "sync-ztools-dir",
        "search-features",
    ] {
        assert!(
            !guest_toml.contains(forbidden),
            "guest-sandbox.toml must not grant {forbidden}"
        );
    }

    assert!(tauri_plugin_aitools::ensure_host_webview("main").is_ok());
    assert!(tauri_plugin_aitools::ensure_host_webview("dsh").is_ok());
    assert!(tauri_plugin_aitools::ensure_host_webview("plugin-todo")
        .unwrap_err()
        .contains("403"));
    for forbidden_new in [
        "search-list-mode",
        "select-list-item",
        "dsh-preload-status",
        "featured-home-items",
        "featured_home_items",
        "resize_main_window",
        "launcher-home-sections",
        "launcher-mutate-state",
        "reveal-in-finder",
        "launcher_home_sections",
        "launcher_mutate_state",
        "reveal_in_finder",
    ] {
        assert!(
            !guest_toml.contains(forbidden_new),
            "guest-sandbox.toml must not grant {forbidden_new}"
        );
    }

    let default_toml = include_str!("../../crates/tauri-plugin-aitools/permissions/default.toml");
    for host_allowed in [
        "allow-launcher-home-sections",
        "allow-launcher-mutate-state",
        "allow-reveal-in-finder",
    ] {
        assert!(
            default_toml.contains(host_allowed),
            "default.toml must grant {host_allowed}"
        );
    }
}

#[test]
fn spec_016_r3_resize_clamp_and_wake_origin_positioning() {
    assert!((super::clamp_main_window_height(10.0) - 58.0).abs() < f64::EPSILON);
    assert!((super::clamp_main_window_height(320.0) - 320.0).abs() < f64::EPSILON);
    assert!((super::clamp_main_window_height(999.0) - 594.0).abs() < f64::EPSILON);
    assert!((super::clamp_main_window_height(f64::NAN) - 58.0).abs() < f64::EPSILON);

    let (x, y) = super::compute_wake_window_origin(0, 0, 3456, 2234, 2.0);
    assert_eq!(x, 928);
    assert_eq!(y, 402);
}

#[test]
fn spec_016_r1_appdata_lmdb_persists_and_indexes_apps_and_plugins() {
    let dir = tempfile::TempDir::new().unwrap();
    let db_dir = dir.path().join("lmdb");
    let builtin = super::resolve_builtin_plugins_dir(None).expect("builtin dir must exist");

    {
        let state = super::AitoolsState::open(&db_dir, None, &[]).unwrap();
        let summary = super::index_startup_sources(&state, Some(&builtin), None);
        assert_eq!(summary.plugins_indexed, 8);
        assert!(summary.plugin_features_indexed >= 8);
        let idx = state.search_index.read().unwrap();
        assert!(!idx.is_empty());
        assert!(state.mounts.get_root("clipboard-history").is_some());
        assert!(state.mounts.get_root("json-codec").is_some());

        state
            .storage
            .put_doc(
                "clipboard-history",
                aitools_core::Document {
                    id: "persist-1".to_string(),
                    rev: None,
                    data: serde_json::json!({ "text": "saved-across-restart" }),
                },
            )
            .unwrap();
    }

    // Reopen at same path and confirm LMDB persistence.
    let reopened = super::AitoolsState::open(&db_dir, None, &[]).unwrap();
    let loaded = reopened
        .storage
        .get_doc("clipboard-history", "persist-1")
        .unwrap()
        .expect("persisted LMDB doc must survive reopen");
    assert_eq!(loaded.data["text"], "saved-across-restart");
}

#[test]
fn spec_016_r3_pre_focus_context_tray_and_focus_hide_guard() {
    let dir = tempfile::TempDir::new().unwrap();
    let state = super::AitoolsState::open(dir.path(), None, &[]).unwrap();
    let clipboard = aitools_native::context::MemoryClipboard::with_text("hello context");
    let (wake, envelope) = super::capture_wake_context("wake-test-1", &clipboard, Some(&state));
    assert_eq!(wake.trace_id, "wake-test-1");
    assert_eq!(envelope.clipboard_preview.as_deref(), Some("hello context"));
    assert!(state.latest_context.lock().unwrap().is_some());

    // Normal focus-loss auto-hides, while a live HITL approval or a drag guard suppresses hide.
    // The approval drives suppression through the broker's pending set, not a stored flag
    // (SPEC-016-R3, SPEC-016-R6b).
    assert!(super::should_auto_hide_on_focus_loss(Some(&state)));
    let run = state.hitl_broker.begin_run("main");
    let card = run.register(
        "dup",
        aitools_core::RiskTier::Tier2DestructiveOrExternal,
        std::time::Duration::from_secs(30),
    );
    assert!(
        !super::should_auto_hide_on_focus_loss(Some(&state)),
        "a pending approval must keep the launcher visible"
    );
    drop(card);
    assert!(
        super::should_auto_hide_on_focus_loss(Some(&state)),
        "releasing the approval must hand auto-hide back to the window"
    );
    state.set_focus_hide_suppressed(true);
    assert!(!super::should_auto_hide_on_focus_loss(Some(&state)));
    state.set_focus_hide_suppressed(false);
    assert!(super::should_auto_hide_on_focus_loss(Some(&state)));
}

#[test]
fn spec_017_r1_window_sizing_drag_capabilities_and_dsh_route() {
    let conf: Value = serde_json::from_str(include_str!("../tauri.conf.json")).unwrap();
    let main_cap: Value =
        serde_json::from_str(include_str!("../capabilities/main-shell.json")).unwrap();
    let app_svelte = include_str!("../../packages/renderer-svelte/src/App.svelte");
    let ipc_ts = include_str!("../../packages/renderer-svelte/src/lib/ipc.ts");
    let global_css = include_str!("../../packages/renderer-svelte/src/styles/global.css");

    assert_eq!(conf["app"]["macOSPrivateApi"], serde_json::json!(true));
    let windows = conf["app"]["windows"].as_array().unwrap();
    assert_eq!(
        windows.len(),
        1,
        "startup must instantiate only the single main WebView; dsh is constructed lazily"
    );
    let main_win = windows.iter().find(|w| w["label"] == "main").unwrap();
    assert_eq!(main_win["width"], serde_json::json!(800));
    assert_eq!(main_win["height"], serde_json::json!(58));
    assert_eq!(main_win["transparent"], serde_json::json!(true));
    assert_eq!(main_win["decorations"], serde_json::json!(false));
    assert!(
        windows.iter().all(|w| w["label"] != "dsh"),
        "dsh window must not be eagerly created in tauri.conf.json"
    );

    let dsh_spec = super::dsh_window_spec();
    assert_eq!(dsh_spec.label, "dsh");
    assert_eq!(dsh_spec.route, "/#dsh");
    assert_eq!(dsh_spec.title, "aitools Developer & Diagnostic Harness");
    assert_eq!(dsh_spec.width, 960.0);
    assert_eq!(dsh_spec.height, 640.0);
    let _: fn(&tauri::AppHandle<tauri::Wry>) = super::open_or_focus_dsh_window;

    assert_eq!(main_cap["windows"], serde_json::json!(["main", "dsh"]));
    let perms = main_cap["permissions"].as_array().unwrap();
    assert!(perms.contains(&serde_json::json!("core:window:allow-set-size")));
    assert!(perms.contains(&serde_json::json!("core:window:allow-start-dragging")));

    assert!(ipc_ts.contains("window.location.hash === \"#dsh\""));
    assert!(ipc_ts.contains("resize_main_window"));
    assert!(ipc_ts.contains("new LogicalSize(800, clamped)"));
    assert!(global_css.contains("background: transparent !important;"));
    assert!(app_svelte.contains("height: 58px;"));
    assert!(app_svelte.contains("max-height: 536px;"));
    assert!(!app_svelte.contains("max-height: 100vh;"));
    assert!(app_svelte.contains("data-tauri-drag-region"));
    assert!(app_svelte.contains("backdrop-filter: blur("));
    assert!(app_svelte.contains("overflow-y: auto;"));
    assert!(app_svelte.contains("<DshPanel"));
}

#[test]
fn spec_017_r2_launcher_aria_keymap_and_ime_composition_guard() {
    let app_svelte = include_str!("../../packages/renderer-svelte/src/App.svelte");
    for required in [
        "role=\"combobox\"",
        "aria-autocomplete=\"list\"",
        "aria-expanded",
        "aria-controls",
        "aria-activedescendant",
        "role=\"listbox\"",
        "role=\"option\"",
        "aria-selected",
        "role=\"alertdialog\"",
        "isComposing",
        "e.keyCode === 229",
        "ArrowDown",
        "ArrowUp",
        "Enter",
        "Escape",
    ] {
        assert!(
            app_svelte.contains(required),
            "App.svelte missing required ARIA/keymap/IME symbol: {required}"
        );
    }
}

#[test]
fn spec_017_r3_enriched_launcher_hit_list_mode_and_tier2_hitl_contract() {
    let dir = tempfile::TempDir::new().unwrap();
    let state = super::AitoolsState::open(dir.path(), None, &[]).unwrap();
    let builtin = super::resolve_builtin_plugins_dir(None).expect("builtin dir must exist");
    let _sync = state.sessions.sync_plugins_directory(&builtin);
    let idx = state.search_index.read().unwrap();
    let decision =
        aitools_ai::launcher::evaluate_launcher_input(&idx, "json", false, false).unwrap();
    let aitools_ai::launcher::LauncherDecision::DeterministicResults { mut matches, .. } = decision
    else {
        panic!("expected deterministic hit for 'json'");
    };
    let hit = matches
        .iter_mut()
        .find(|h| h.plugin_id == "json-codec")
        .expect("json-codec hit must exist");
    hit.kind = state
        .sessions
        .classify_hit_kind(&hit.plugin_id, &hit.feature_code)
        .or_else(|| hit.kind.clone());
    assert_eq!(hit.kind.as_deref(), Some("wasm"));
    hit.icon
        .get_or_insert_with(|| "data:image/svg+xml;base64,PHN2Zz48L3N2Zz4=".to_string());
    let serialized = serde_json::to_value(&*hit).unwrap();
    for key in [
        "feature_code",
        "plugin_id",
        "label",
        "plugin_name",
        "description",
        "icon",
        "kind",
        "score",
        "match_type",
        "confidence",
        "explain",
    ] {
        assert!(serialized.get(key).is_some(), "missing LauncherHit.{key}");
    }

    let ipc_ts = include_str!("../../packages/renderer-svelte/src/lib/ipc.ts");
    let store_ts = include_str!("../../packages/renderer-svelte/src/stores/launcher.svelte.ts");
    let app_svelte = include_str!("../../packages/renderer-svelte/src/App.svelte");
    assert!(ipc_ts.contains("kind: \"list_mode\""));
    assert!(ipc_ts.contains("plugin:aitools|featured_home_items"));
    assert!(ipc_ts.contains("plugin:aitools|search_list_mode"));
    assert!(ipc_ts.contains("plugin:aitools|select_list_item"));
    assert!(store_ts.contains("hitl_suspended"));
    assert!(app_svelte.contains("class=\"app-grid\""));
    assert!(app_svelte.contains("<mark class=\"highlight\">"));
    assert!(app_svelte.contains("{#if !tier2}"));
    assert!(app_svelte.contains("Approve Session"));
}

fn srgb_luminance(hex: &str) -> f64 {
    let hex = hex.trim_start_matches('#');
    let r = u8::from_str_radix(&hex[0..2], 16).unwrap();
    let g = u8::from_str_radix(&hex[2..4], 16).unwrap();
    let b = u8::from_str_radix(&hex[4..6], 16).unwrap();
    let lin = |c: u8| {
        let x = f64::from(c) / 255.0;
        if x <= 0.03928 {
            x / 12.92
        } else {
            ((x + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * lin(r) + 0.7152 * lin(g) + 0.0722 * lin(b)
}

fn wcag_contrast(fg: &str, bg: &str) -> f64 {
    let l1 = srgb_luminance(fg);
    let l2 = srgb_luminance(bg);
    let (hi, lo) = if l1 >= l2 { (l1, l2) } else { (l2, l1) };
    (hi + 0.05) / (lo + 0.05)
}

#[test]
fn spec_017_r4_design_tokens_contrast_theme_cascade_and_mark_scale() {
    let global_css = include_str!("../../packages/renderer-svelte/src/styles/global.css");
    let mark_svelte =
        include_str!("../../packages/renderer-svelte/src/components/AToolsMark.svelte");
    let dsh_svelte = include_str!("../../packages/renderer-svelte/src/components/DshPanel.svelte");

    for required in [
        ":root[data-atools-theme=\"light\"]",
        ":root[data-atools-theme=\"dark\"]",
        ":root:not([data-atools-theme=\"light\"])",
        "\"PingFang SC\"",
        "\"Hiragino Sans GB\"",
        "\"Microsoft YaHei\"",
        ":focus-visible",
        "prefers-reduced-motion: reduce",
    ] {
        assert!(
            global_css.contains(required),
            "global.css missing {required}"
        );
    }

    // Light semantic colors on light translucent shell (`#f4f4f4` / `#e8eaed`) and dark colors on dark translucent shell (`#303133` / `#383a3e`).
    for (fg, bg) in [
        ("#1f2328", "#f4f4f4"),
        ("#47505c", "#f4f4f4"),
        ("#525963", "#f4f4f4"),
        ("#047857", "#f4f4f4"),
        ("#065f46", "#f4f4f4"),
        ("#c2410c", "#f4f4f4"),
        ("#9a3412", "#f4f4f4"),
        ("#b42318", "#f4f4f4"),
        ("#854d0e", "#f4f4f4"),
        ("#f3f4f6", "#303133"),
        ("#c6cbd2", "#303133"),
        ("#aeb5bf", "#303133"),
        ("#34d399", "#303133"),
        ("#6ee7b7", "#303133"),
        ("#fb923c", "#303133"),
        ("#fdba74", "#303133"),
        ("#fecaca", "#303133"),
        ("#fbbf24", "#383a3e"),
        ("#052e16", "#34d399"),
    ] {
        assert!(
            global_css.contains(fg),
            "expected palette color {fg} in global.css"
        );
        let ratio = wcag_contrast(fg, bg);
        assert!(
            ratio >= 4.5,
            "WCAG AA contrast failed for {fg} on {bg}: {ratio:.2}"
        );
    }

    assert!(mark_svelte.contains("--mark-size: 20px;"));
    assert!(mark_svelte.contains("--mark-size: 36px;"));
    assert!(mark_svelte.contains("--mark-size: 72px;"));
    assert!(dsh_svelte.contains("overflow-x: auto;"));
    assert!(dsh_svelte.contains("min-height: 0;"));
}
