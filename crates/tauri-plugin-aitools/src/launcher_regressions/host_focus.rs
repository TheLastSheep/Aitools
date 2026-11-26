//! Source contracts for desktop window activation and keyboard focus wiring.

#[test]
fn spec_016_r3_macos_reopen_without_windows_wakes_launcher() {
    let host = include_str!("../../../../src-tauri/src/desktop_runtime.rs");
    let reopen = host
        .split("RunEvent::Reopen")
        .nth(1)
        .expect("macOS reopen handler");
    let arm = reopen.split("_ => {}").next().unwrap();
    assert!(arm.contains("if interactive && !has_visible_windows"));
    assert!(arm.contains("handle_wake_hotkey(app_handle)"));
}

#[test]
fn spec_016_r3_wake_focuses_launcher_webview_after_capture() {
    let host = include_str!("../../../../src-tauri/src/lib.rs");
    let wake = host
        .split("fn handle_wake_hotkey")
        .nth(1)
        .unwrap()
        .split("\n}\n")
        .next()
        .unwrap();
    let capture = wake.find("capture_wake_context(").unwrap();
    let present = wake.find("launcher_focus::present_launcher(&win)").unwrap();
    let publish = wake.find("channel.publish(payload)").unwrap();
    assert!(capture < present && present < publish);

    let bridge = include_str!("../../../../src-tauri/src/launcher_focus.rs");
    let focus_input = bridge
        .split_once("fn focus_launcher_input")
        .unwrap()
        .1
        .split_once('}')
        .unwrap()
        .0;
    let window_focus = focus_input.find("window.set_focus()").unwrap();
    let webview_focus = focus_input.find("window.as_ref().set_focus()").unwrap();
    assert!(window_focus < webview_focus);
}

#[test]
fn spec_016_r3_inside_drop_restores_launcher_input_focus() {
    let host = include_str!("../../../../src-tauri/src/launcher_focus.rs");
    let restore = host
        .split_once("FocusLossAction::Refocus => {")
        .unwrap()
        .1
        .split_once('}')
        .unwrap()
        .0;
    assert!(
        restore.contains("focus_launcher_input(&target)"),
        "the accepted drop must restore the WebView as well as the outer window"
    );
}

#[test]
fn spec_016_r3e_macos_wake_uses_one_native_order_and_keeps_webview_focus() {
    let root = include_str!("../../../../src-tauri/src/lib.rs");
    let wake = root.split_once("fn handle_wake_hotkey").unwrap().1;
    let wake = wake.split_once("\n}\n").unwrap().0;
    assert!(wake.contains("launcher_focus::present_launcher(&win)"));
    assert!(!wake.contains("win.show()"));

    let bridge = include_str!("../../../../src-tauri/src/launcher_focus.rs");
    let presenter = bridge.split_once("fn present_launcher").unwrap().1;
    let presenter = presenter.split_once("\n}\n").unwrap().0;
    let macos = presenter.find("#[cfg(target_os = \"macos\")]").unwrap();
    let present = presenter.find("present_launcher_appkit(window)").unwrap();
    let focus_webview = presenter.find("window.as_ref().set_focus()").unwrap();
    let skip_fallback = presenter.find("return;").unwrap();
    let fallback = presenter.find("window.show()").unwrap();
    assert!(macos < present && present < focus_webview && focus_webview < skip_fallback);
    assert!(skip_fallback < fallback && presenter.contains("focus_launcher_input(window)"));
    let native = include_str!("../../../aitools-native/src/launcher_presentation.rs");
    assert_eq!(native.matches(".makeKeyAndOrderFront(").count(), 1);
    assert!(
        native.find(".makeKeyAndOrderFront(").unwrap()
            < native.find(".activateIgnoringOtherApps(").unwrap()
    );
}

#[test]
fn spec_016_draw_witness_is_opt_in_and_does_not_force_display() {
    let panel = include_str!("../../../../src-tauri/examples/support/visible_panel.rs");
    let predicate = panel.split_once("fn observes_draw(self)").unwrap().1;
    let predicate = predicate.split_once("pub fn successor_mode").unwrap().0;
    assert!(predicate.contains("matches!(self, Self::DeferredTiming)"));
    assert!(predicate.contains("matches!(self, Self::FrameControl)"));
    assert!(predicate.contains("AITOOLS_FIXTURE_DRAW_CLOCK"));
    assert!(panel.contains("if chrome.observes_draw()"));
    let draw = include_str!("../../../../src-tauri/examples/support/visible_field_draw.rs");
    assert!(!draw.contains("setNeedsDisplay"));
    assert!(!draw.contains("displayIfNeeded"));
    let ordinary_draw = draw.find("drawRect: rect").unwrap();
    let observe = draw.find(".finish(tick)").unwrap();
    assert!(ordinary_draw < observe);
    let owner = include_str!("../../../../src-tauri/examples/support/visible_owner.rs");
    let arm = owner.find("controls.arm_draw(queued)").unwrap();
    let order = owner.find("panel.makeKeyAndOrderFront(None)").unwrap();
    assert!(arm < order);
}

#[test]
fn spec_016_live_editor_hides_only_after_accepted_submission() {
    let delegate = include_str!("../../../../src-tauri/examples/support/visible_owner_delegate.rs");
    let returns = delegate.split_once("fn handle_field_command").unwrap().1;
    let returns = returns.split_once("fn new").unwrap().0;
    let ime = returns.find("if editor.hasMarkedText()").unwrap();
    let accepted = returns
        .find("selection.submit(&editor.string(), owner.wake_number.get())")
        .unwrap();
    let hide = returns.find("owner.hide()").unwrap();
    assert!(ime < accepted && accepted < hide);
    assert!(returns
        .contains("if submitted == Some(Accepted::Application) {\n                owner.hide();"));
    assert!(returns.contains(
        "if submitted.is_some() && selection.hide_after_submit() {\n                owner.hide();"
    ));
    let route = include_str!("../../../../src-tauri/examples/support/visible_html_fixture.rs");
    assert!(route.contains("install_shortcut_handler(&owner, false)"));
    let collected = route.find("selected.recv_timeout(").unwrap();
    let verified = route[collected..]
        .find("check_hidden(owner.get(mtm))")
        .unwrap()
        + collected;
    let launch = route.find("companion::run(").unwrap();
    assert!(collected < verified && verified < launch);
}

#[test]
fn spec_016_native_handoff_observer_brackets_registration() {
    let handshake =
        include_str!("../../../../src-tauri/examples/support/autonomous_replacement.rs");
    let old = handshake.split_once("let release = ||").unwrap().1;
    let (release, rest) = old.split_once("let mut claim = ||").unwrap();
    assert!(release.find("release()?;").unwrap() < release.find("released = true;").unwrap());
    assert!(
        release.find("released = true;").unwrap()
            < release.find("TransferStage::Released").unwrap()
    );
    let (claim, ordering) = rest.split_once("if transfer.claim_first {").unwrap();
    let go = claim.find("peer.write_all(b\"g\")?;").unwrap();
    let acquired = claim.find("expect(peer, b'g')?;").unwrap();
    assert!(go < acquired && acquired < claim.find("TransferStage::Claimed").unwrap());
    let (first, ordering) = ordering.split_once("} else {").unwrap();
    let (last, commit) = ordering.split_once("let transfer_us").unwrap();
    assert!(first.find("claim()?;").unwrap() < first.find("release()?;").unwrap());
    assert!(last.find("release()?;").unwrap() < last.find("claim()?;").unwrap());
    assert!(commit.contains("peer.write_all(&commit)?;"));
    let rollback = commit
        .split_once("if released && transfer.claim_first {")
        .unwrap()
        .1;
    let (overlap, serial) = rollback.split_once("} else {").unwrap();
    assert!(overlap.find("reclaim()").unwrap() < overlap.find("drop(child)").unwrap());
    assert!(serial.find("drop(child)").unwrap() < serial.find("reclaim()").unwrap());
    let successor = handshake.split_once("fn await_commit(").unwrap().1;
    let wait = successor.find("expect(&mut peer, b'g')?;").unwrap();
    let claim = successor.find("claim()?;").unwrap();
    let ack = successor.find("peer.write_all(b\"g\")?;").unwrap();
    assert!(wait < claim && claim < ack);
    let owner = include_str!("../../../../src-tauri/examples/support/visible_owner.rs");
    assert!(
        owner.find("retirement_epoch.take()").unwrap()
            < owner.find("release_at_epoch(epoch)").unwrap()
    );
    let release = owner.split_once("fn release_at_epoch(").unwrap().1;
    assert!(
        release.find("self.wake_number.get() == epoch").unwrap()
            < release.find("self.release_if_idle()").unwrap()
    );
}

#[test]
fn spec_016_indexed_native_panel_submits_only_current_plugin_row() {
    let route = include_str!("../../../../src-tauri/examples/support/visible_html_fixture.rs");
    assert!(route.contains("Policy::IndexedPlugin"));
    let owner = include_str!("../../../../src-tauri/examples/support/visible_owner_results.rs");
    assert!(owner.contains("selection.bind(&value, query, &hit)"));
    let selection =
        include_str!("../../../../src-tauri/examples/support/visible_editor_fixture.rs");
    let bind = selection.split_once("fn bind(").unwrap().1;
    assert!(bind.contains("Policy::IndexedPlugin"));
    assert!(bind.contains("html_plugins.contains(&hit.plugin_id) && can_submit_plugin_text("));
    let host = include_str!("../../../../src-tauri/examples/support/indexed_html_host.rs");
    assert!(host.contains(".launch_companion_html_alias(&plugin, &feature, &query, &trace_id)"));
    assert!(host.contains("app.get_webview_window(\"main\").is_none()"));
}

#[test]
fn spec_016_indexed_html_reaps_before_claim_first_rotation() {
    let route = include_str!("../../../../src-tauri/examples/support/visible_html_fixture.rs");
    let editor = include_str!("../../../../src-tauri/examples/support/visible_editor_fixture.rs");
    assert!(editor.contains("struct Submission"));
    let run = route.split_once("fn run_sessions(").unwrap().1;
    let reaped = run.find("let retirement = companion::run(").unwrap();
    let rotate = run.find("autonomous_replacement::replace(").unwrap();
    assert!(reaped < rotate);
    assert!(run[rotate..].contains("release_at_epoch(wake)"));
    assert!(run[rotate..].contains("claim_first: indexed"));
    let setup = route.split_once("pub fn run_html_fixture(").unwrap().1;
    let registered = setup.find("owner.standby.claim_shortcut()?").unwrap();
    let await_commit = setup.find("autonomous_replacement::await_commit(").unwrap();
    let present = setup.find("owner.transition(Visibility::commit)").unwrap();
    assert!(registered < await_commit && await_commit < present);
}

#[test]
fn spec_016_indexed_guest_destruction_drives_retirement() {
    let host = include_str!("../../../../src-tauri/examples/support/indexed_html_host.rs");
    assert!(!host.contains("Request::Shutdown"));
    let served = host.split_once("pub(super) fn await_guest(").unwrap();
    let (launch, lifecycle) = served;
    assert!(launch.find("await_guest(app").unwrap() < launch.find("HtmlEvent::Retired").unwrap());
    let observe = lifecycle.find("window.on_window_event(").unwrap();
    let destroyed = lifecycle.find("WindowEvent::Destroyed").unwrap();
    let visible = lifecycle.find("acknowledge(GuestStage::Visible)?").unwrap();
    let removed = lifecycle
        .find("app.get_webview_window(window_label).is_none()")
        .unwrap();
    assert!(observe < destroyed && destroyed < visible && visible < removed);
}

#[test]
fn spec_016_indexed_html_signal_exit_uses_reaped_status_before_rotation() {
    let route = include_str!("../../../../src-tauri/examples/support/visible_html_fixture.rs");
    let run = route.split_once("fn run_sessions(").unwrap().1;
    let companion = run.find("let retirement = companion::run(").unwrap();
    let failed = run.find("\"host-failed\"").unwrap();
    let rotate = run.find("autonomous_replacement::replace(").unwrap();
    assert!(companion < failed && failed < rotate);
    assert!(run[rotate..].contains("release_at_epoch(wake)"));

    let lifecycle = include_str!("../../../../src-tauri/examples/support/visible_html_session.rs");
    let active = lifecycle.find("\"active\"").unwrap();
    let eof = lifecycle
        .find("let acknowledged = !rx.fill_buf()?.is_empty()")
        .unwrap();
    let reaped = lifecycle.find("let status = reap_after_eof(").unwrap();
    let classified = lifecycle
        .find("classify_exit(indexed, acknowledged, status)")
        .unwrap();
    assert!(active < eof && eof < reaped && reaped < classified);
    assert!(lifecycle.contains("child.try_wait()?"));
    assert!(lifecycle.contains("(true, false, false, Some(signal))"));
}

#[test]
fn spec_016_run_loop_witness_is_bounded_and_opt_in() {
    let timing = include_str!("../../../../src-tauri/examples/support/visible_owner_timing.rs");
    let setup = timing.split_once("fn prepare(").unwrap().1;
    let setup = setup.split_once("fn arm_loop(").unwrap().0;
    assert!(setup.contains("matches!(chrome, Chrome::FrameControl)"));
    assert!(setup.contains("AITOOLS_FIXTURE_DRAW_CLOCK"));
    assert!(setup.contains("AITOOLS_FIXTURE_RUN_LOOP_CLOCK"));
    let witness = include_str!("../../../../src-tauri/examples/support/visible_run_loop.rs");
    assert!(witness.contains("points: [Point; MAX_POINTS]"));
    assert!(witness.contains("self.overflow = true"));
    assert!(witness.contains("self.observer.invalidate()"));
    let callback = witness.split_once("fn observe(").unwrap().1;
    let callback = callback.split_once("fn arm(").unwrap().0;
    assert!(callback.contains("mark(phase, tick)"));
    assert!(!callback.contains("exec_async"));
    assert!(!callback.contains("eprintln!"));
    let draw = include_str!("../../../../src-tauri/examples/support/visible_field_draw.rs");
    assert!(draw.find("timing::draw_enter()").unwrap() < draw.find("drawRect: rect").unwrap());
    assert!(draw.find("drawRect: rect").unwrap() < draw.find("timing::draw_return(").unwrap());
}

#[test]
fn spec_016_indexed_row_navigation_keeps_rendered_identity() {
    let delegate = include_str!("../../../../src-tauri/examples/support/visible_owner_delegate.rs");
    let editor = include_str!("../../../../src-tauri/examples/support/visible_editor_fixture.rs");
    let results = include_str!("../../../../src-tauri/examples/support/visible_owner_results.rs");
    let command = delegate.split_once("fn handle_field_command(").unwrap().1;
    let ime = command.find("if editor.hasMarkedText()").unwrap();
    let enter = command.find("selection.submit(").unwrap();
    let arrow = command.find("selection.step(direction)").unwrap();
    assert!(ime < enter && ime < arrow);
    assert!(command.contains("controls.show_selection(Some(index))"));
    assert!(editor.contains("if !self.is_indexed()"));
    assert!(results.find("row.setStringValue(").unwrap() < results.find("rendered.push(").unwrap());
    assert!(results.contains("selection.render(rendered)"));
}

#[test]
fn spec_016_native_text_view_is_wake_scoped() {
    let view = include_str!("../../../../src-tauri/examples/support/visible_native_text.rs");
    assert!(
        view.contains("owner.phase.get() == Visibility::Open && owner.wake_number.get() == wake")
    );
    assert!(view.contains("list.queue_selection(&editor.string())"));
    let route = include_str!("../../../../src-tauri/examples/support/visible_html_fixture.rs");
    let native = route.find("text_companion::run(").unwrap();
    let rotation = route[native..]
        .find("autonomous_replacement::replace(")
        .unwrap();
    assert!(route[native + rotation..].contains("release_at_epoch(wake)"));
    let host = include_str!("../../../../src-tauri/examples/support/native_text_host.rs");
    assert!(host.contains("app.webview_windows().is_empty()"));
}

#[test]
fn spec_016_unified_handoff_unheld_does_not_wait_for_observer() {
    let source = include_str!("../../../../src-tauri/examples/support/visible_html_fixture.rs");
    let run = source.split_once("fn run_sessions(").unwrap().1;
    assert!(run.contains("if !unheld {\n            expect(&mut input, b\"rotate\\n\")?;"));
    let release = run
        .split_once("let committed = autonomous_replacement::replace(")
        .unwrap()
        .1;
    let observed = release.find("if !unheld {").unwrap();
    let wait = release
        .find("expect(&mut input, b\"transfer\\n\")?")
        .unwrap();
    let bound = release.find("owner.release_at_epoch(wake)").unwrap();
    assert!(observed < wait && wait < bound);
    assert!(release.contains("claim_first: indexed"));
}

#[test]
fn spec_016_packaged_native_loop_never_reads_stdin() {
    let packaged =
        include_str!("../../../../src-tauri/examples/support/visible_packaged_runtime.rs");
    assert!(!packaged.contains("stdin"));
    assert!(packaged.contains("thread::park()"));
    assert!(packaged.contains("dismissed.try_recv()"));
    assert!(
        packaged.find("text_companion::run(").unwrap()
            < packaged.find("autonomous_replacement::replace(").unwrap()
    );
    assert!(packaged.contains("release_at_epoch(wake)"));
    assert!(packaged.contains("claim_first: true"));
}

#[test]
fn spec_016_preview_selection_capture_precedes_activation() {
    let owner = include_str!("../../../../src-tauri/examples/support/visible_owner.rs");
    let presentation = owner
        .split_once("fn present(")
        .unwrap()
        .1
        .split_once("fn hide(")
        .unwrap()
        .0;
    let packaged = presentation.split_once("if packaged {").unwrap().1;
    let (selection_only, rest) = packaged.split_once("} else {").unwrap();
    assert!(selection_only.contains("wake_selection::with_pre_focus_selection(&trace_id,"));
    assert!(selection_only.contains("self.prepare_controls(mtm)"));
    assert!(!selection_only.contains("SystemClipboard"));
    assert!(rest.find("show_wake_selection(").unwrap() < rest.find(".activate();").unwrap());
    let helper = include_str!("../../../../src-tauri/examples/support/visible_wake_selection.rs");
    assert!(helper.contains("capture_wake_selection(trace_id, MAX_QUERY_BYTES)"));
    assert!(!helper.contains("SystemClipboard"));
    let start = helper.find("spawn_scoped(scope, capture)").unwrap();
    let controls = helper.find("let controls = prepare_controls();").unwrap();
    let join = helper.find("task.join().ok()").unwrap();
    assert!(start < controls && controls < join);
    assert!(owner
        .split_once("fn hide(")
        .unwrap()
        .1
        .contains("self.clear_wake_selection();"));
}

#[test]
fn spec_016_packaged_backed_control_is_opt_in_and_still_builds_editor_lazily() {
    let fixture = include_str!("../../../../src-tauri/examples/support/visible_html_fixture.rs");
    let chrome = fixture
        .split_once("let chrome = if route == Some(IndexedRoute::Packaged)")
        .unwrap()
        .1;
    let chrome = chrome.split_once("let owner = Owner::prepare(").unwrap().0;
    assert!(chrome.contains("AITOOLS_NATIVE_PREVIEW_BACKED"));
    assert!(chrome.contains("value == \"1\""));
    assert!(chrome.contains("Chrome::FrameControl") && chrome.contains("Chrome::Borderless"));
    let owner = include_str!("../../../../src-tauri/examples/support/visible_owner.rs");
    let prepare = owner
        .split_once("impl Owner {")
        .unwrap()
        .1
        .split_once("fn attach_controls(")
        .unwrap()
        .0;
    assert!(
        prepare.contains("controls: OnceCell::new()") && !prepare.contains("prepare_controls(")
    );
}

#[test]
fn spec_016_packaged_alias_catalog_skips_system_app_scan() {
    let startup = include_str!("../../../../src-tauri/examples/support/visible_html_fixture.rs");
    assert!(startup
        .contains("(route == Some(IndexedRoute::Packaged)).then_some(super::MAX_QUERY_BYTES)"));
    assert!(startup.contains("ResidentCatalog::load_with(roots.clone(), declared_alias_bytes,"));
    let source = include_str!("../../../../src-tauri/examples/support/resident_catalog.rs");
    let load = source.split_once("pub fn load_with(").unwrap().1;
    let (catalog, plugin_scan) = load.split_once("let mut plugin_count = 0;").unwrap();
    let (alias_only, full) = catalog
        .split_once("if declared_alias_bytes.is_some() {")
        .unwrap()
        .1
        .split_once("} else {")
        .unwrap();
    assert!(alias_only.contains("(None, 0, Vec::new())"));
    assert!(!alias_only.contains("system_features"));
    assert!(full.contains("system_features()?"));
    assert!(plugin_scan.contains("retain_declared_aliases("));
    assert!(plugin_scan.contains("if let Some(first_app)"));
}

#[test]
fn spec_016_packaged_regex_completion_is_scoped() {
    let catalog = include_str!("../../../../src-tauri/examples/support/resident_catalog.rs");
    assert!(catalog.contains("rule.type_ == CmdType::Regex && plugin.wasm_entry.is_none()"));
    let runtime =
        include_str!("../../../../src-tauri/examples/support/visible_packaged_runtime.rs");
    assert!(runtime.contains("index.search_text_content(&query.editor)"));
    let selection =
        include_str!("../../../../src-tauri/examples/support/visible_editor_fixture.rs");
    assert!(selection.contains("!self.apps.borrow().accepts(query)"));
    assert!(selection.contains("rows.contains_plugin(&hit.plugin_id, &hit.feature_code)"));
    assert!(selection.contains("query: query.editor.clone()"));
    let worker = include_str!("../../../../src-tauri/examples/support/native_text_host.rs");
    assert!(worker.contains("if matches!(lifetime, GuestLifetime::Preview(_))"));
}

#[test]
fn spec_017_signed_operator_input_never_posts_keys() {
    let observer = include_str!("../../../../tests/native/macos/signed_preview_operator_input.py");
    assert!(observer.contains(r#"preview.wake("preview-source-todo""#));
    assert!(observer.contains(r#"preview.event("edited true""#));
    assert!(observer.contains(r#"preview.key("input").stdout"#));
    for injected in [
        r#"preview.key("keys""#,
        "preview.enter(",
        "preview.open(",
        "CGEvent",
        "pasteboard",
    ] {
        assert!(
            !observer.contains(injected),
            "operator witness may not use {injected}"
        );
    }
}

#[test]
fn spec_000_exact_window_observation_never_counts_as_first_frame() {
    let probe = include_str!("../../../../tests/native/macos/preview_wake_frame.swift");
    assert!(probe.contains("if observeOffscreen, !hasBackground, let hidden"));
    assert!(probe.contains("isExactOffscreenPanel(owner, hidden.windowID"));
    assert!(probe.contains("(hasBackground || quietWindow), !output.hasPreWakeForeground()"));
    assert!(probe.contains("hidden.map({ $0.windowID == panel.windowID })"));
    assert!(probe.contains("isOnlyVisiblePanel(owner, panel.windowID)"));
    assert!(probe.contains(
        "let marker = observeOffscreen ? \"native-preview-observed-frame-upper-bound-ms\""
    ));
    assert!(probe.contains(": excludeOthers ? \"native-preview-exclusive-first-frame-ms\" : \"native-preview-first-frame-ms\""));
    // Exclusive capture admits later windows, so attribution is checked after the frame.
    assert!(probe.contains("guard admitted.map(\\.windowID) == panels.map(\\.windowID) else {"));
    assert!(
        probe.contains("SCContentFilter(display: display, excludingWindows: everything.windows)")
    );
}

#[test]
fn spec_000_deferred_wake_stage_probe_keeps_backing_lazy() {
    let standby = include_str!("../../../../src-tauri/examples/support/native_standby.rs");
    assert!(standby.contains("Chrome::Borderless | Chrome::FrameControl | Chrome::DeferredTiming"));
    assert!(standby.contains("let frame_control = matches!(chrome, Some(Chrome::FrameControl));"));
    assert!(standby.contains("borderless_key_panel(mtm, !frame_control)"));
    let preview = include_str!("../../../../src-tauri/examples/support/visible_html_fixture.rs");
    assert!(preview.contains("else if route == Some(IndexedRoute::Packaged)\n        && std::env::var_os(\"AITOOLS_NATIVE_PREVIEW_WAKE_STAGES\")"));
    assert!(preview.contains("let _loop_witness = matches!(chrome, Chrome::DeferredTiming)"));
    let timing = include_str!("../../../../src-tauri/examples/support/visible_owner_timing.rs");
    assert!(timing.contains(r#"var_os("AITOOLS_FIXTURE_RUN_LOOP_CLOCK")"#));
    let driver = include_str!("../../../../tests/native/macos/signed_native_preview_smoke.py");
    assert!(driver.contains("--wake-stages requires --signed-source without other exercise modes"));
}

#[test]
fn spec_000_packaged_preview_orders_key_before_activation() {
    let owner = include_str!("../../../../src-tauri/examples/support/visible_owner.rs");
    let present = owner.split_once("fn present(").unwrap().1;
    let (before, after) = present
        .split_once("let app = NSApplication::sharedApplication(mtm);")
        .unwrap();
    assert!(before.contains(".is_some_and(Selection::is_packaged)"));
    assert!(before.contains("with_pre_focus_selection"));
    assert!(after.trim_start().starts_with("if packaged {"));
    let (compare, editor) = after.split_once("controls.field.selectText(None)").unwrap();
    let (packaged, unbundled) = compare.split_once("} else {").unwrap();
    let order = "panel.makeKeyAndOrderFront(None)";
    let activate = "app.activate()";
    assert!(packaged.find(order).unwrap() < packaged.find(activate).unwrap());
    assert!(unbundled.find(activate).unwrap() < unbundled.find(order).unwrap());
    assert!(editor.contains("self.wait_for_key_panel(wake)"));
    assert!(!present.contains("AITOOLS_NATIVE_PREVIEW_ORDER_FIRST"));
}
