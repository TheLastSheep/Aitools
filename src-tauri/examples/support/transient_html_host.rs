//! Drive a trusted v1 HTML fixture through real window launch and caller-checked guest storage.

use std::{
    io::{self, Write},
    thread,
    time::{Duration, Instant},
};

use anyhow::{bail, ensure, Context};
use serde_json::{json, Value};
use tauri::{AppHandle, Manager, WebviewWindow, Wry};
use tauri_plugin_aitools::{session::LaunchResult, AitoolsState};

use crate::{
    transient_html_protocol::{HtmlEvent, FIRST, FIRST_QUERY, FIXTURE},
    transient_list_protocol::{self as wire, Request},
};
const LABEL: &str = "plugin-aitools-split-html-fixture";
const OBSERVATION: &str = "fixture-html-history";
const DEADLINE: Duration = Duration::from_secs(8);

pub fn ready(app: &AppHandle<Wry>) {
    tauri_plugin_aitools::hide_plugin_windows_for_fixture(app);
    run(app, exercise);
}

pub fn ready_visible(app: &AppHandle<Wry>) {
    run(app, exercise_visible);
}

pub(super) fn run(app: &AppHandle<Wry>, exercise: fn(&AppHandle<Wry>) -> anyhow::Result<()>) {
    let app = app.clone();
    let exit = app.clone();
    if let Err(error) = thread::Builder::new()
        .name("transient-html-fixture".into())
        .spawn(move || {
            let code = match exercise(&app) {
                Ok(()) => 0,
                Err(error) => {
                    eprintln!("Transient HTML verification failed: {error:#}");
                    2
                }
            };
            app.exit(code);
        })
    {
        eprintln!("Transient HTML worker could not start: {error}");
        exit.exit(2);
    }
}

fn exercise(app: &AppHandle<Wry>) -> anyhow::Result<()> {
    ensure!(
        app.get_webview_window("main").is_none(),
        "launcher WebView must not be created"
    );
    let state = app.state::<AitoolsState>();
    ensure!(
        state.mounts.get_root(FIXTURE).is_some(),
        "HTML fixture not mounted"
    );
    ensure!(
        state.storage.get_doc(FIXTURE, OBSERVATION)?.is_none(),
        "HTML fixture requires a fresh profile"
    );
    let started = Instant::now();
    let first = launch(app, &state, FIRST, FIRST_QUERY)?;
    ensure!(
        !first.is_visible()?,
        "hidden fixture presented on first launch"
    );
    await_history(&state, &json!(["first:split-html-first"]))?;
    let first_us = started.elapsed().as_micros();

    let start_reuse = Instant::now();
    let reused = launch(app, &state, "reuse", "split-html-reuse")?;
    await_history(
        &state,
        &json!(["first:split-html-first", "reuse:split-html-reuse"]),
    )?;
    let reuse_us = start_reuse.elapsed().as_micros();
    ensure!(
        !first.is_visible()? && !reused.is_visible()?,
        "hidden guest became visible on reuse"
    );
    close_document(app, reused)?;

    let start_reopen = Instant::now();
    let reopened = launch(app, &state, "reopen", "split-html-reopen")?;
    await_history(&state, &json!(["reopen:split-html-reopen"]))?;
    let reopen_us = start_reopen.elapsed().as_micros();
    close_document(app, reopened)?;
    ensure!(
        app.get_webview_window("main").is_none(),
        "companion created an unexpected main WebView"
    );
    let mut out = io::stdout().lock();
    writeln!(
        out,
        "{}",
        json!({"event": "html_verified", "first_us": first_us,
                              "reuse_us": reuse_us, "reopen_us": reopen_us})
    )?;
    out.flush()?;
    Ok(())
}

fn exercise_visible(app: &AppHandle<Wry>) -> anyhow::Result<()> {
    ensure!(app.get_webview_window("main").is_none());
    let state = app.state::<AitoolsState>();
    ensure!(
        state.storage.get_doc(FIXTURE, OBSERVATION)?.is_none(),
        "HTML fixture requires a fresh profile"
    );
    let entries = state
        .search_index
        .read()
        .map_err(|_| anyhow::anyhow!("host index unavailable"))?
        .len();
    let mut input = io::stdin().lock();
    let mut output = io::stdout().lock();
    ensure!(
        matches!(wire::read(&mut input)?, Request::Enter { plugin, feature, query }
        if plugin == FIXTURE && feature == FIRST && query == FIRST_QUERY),
        "expected exact native HTML entry"
    );
    let started = Instant::now();
    let first = launch(app, &state, FIRST, FIRST_QUERY)?;
    await_history(&state, &json!(["first:split-html-first"]))?;
    ensure!(first.is_visible()?, "first guest window is not visible");
    let first_us = u64::try_from(started.elapsed().as_micros())?;
    let reuse = Instant::now();
    let window = launch(app, &state, "reuse", "split-html-reuse")?;
    await_history(
        &state,
        &json!(["first:split-html-first", "reuse:split-html-reuse"]),
    )?;
    ensure!(window.is_visible()?, "reused guest window is not visible");
    wire::write(
        &mut output,
        &HtmlEvent::Opened {
            first_us,
            reuse_us: u64::try_from(reuse.elapsed().as_micros())?,
            entries,
        },
    )?;
    ensure!(matches!(wire::read(&mut input)?, Request::Shutdown {}));
    ensure!(window.is_visible()?, "guest disappeared before close");
    retire_document(app, window)?;
    ensure!(app.get_webview_window("main").is_none());
    wire::write(&mut output, &HtmlEvent::Retired {})
}

fn launch(
    app: &AppHandle<Wry>,
    state: &AitoolsState,
    feature: &str,
    query: &str,
) -> anyhow::Result<WebviewWindow<Wry>> {
    let trace = format!("transient-html-{}-{feature}", std::process::id());
    let LaunchResult::OpenedWindow {
        plugin_id,
        window_label,
        ..
    } = state
        .sessions
        .launch_companion_text(FIXTURE, feature, query, &trace)?
    else {
        bail!("fixture did not route to HTML");
    };
    ensure!(
        plugin_id == FIXTURE && window_label == LABEL,
        "unexpected HTML result identity"
    );
    let window = app
        .get_webview_window(LABEL)
        .context("guest window not registered")?;
    Ok(window)
}

fn await_history(state: &AitoolsState, expected: &Value) -> anyhow::Result<()> {
    await_condition(
        || {
            let doc = state.storage.get_doc(FIXTURE, OBSERVATION)?;
            Ok(doc.is_some_and(|doc| {
                &doc.data["history"] == expected && doc.data["bridge_ok"] == true
            }))
        },
        "exact HTML action history was not written through the guest's storage protocol",
    )
}

fn close_document(app: &AppHandle<Wry>, window: WebviewWindow<Wry>) -> anyhow::Result<()> {
    ensure!(
        !window.is_visible()?,
        "fixture must remain hidden through close"
    );
    retire_document(app, window)
}

pub(super) fn retire_document(
    app: &AppHandle<Wry>,
    window: WebviewWindow<Wry>,
) -> anyhow::Result<()> {
    let label = window.label().to_owned();
    window.close()?;
    await_condition(
        || Ok(app.get_webview_window(&label).is_none()),
        "closed guest still registered",
    )
}

pub(super) fn await_condition(
    mut check: impl FnMut() -> anyhow::Result<bool>,
    error: &str,
) -> anyhow::Result<()> {
    let start = Instant::now();
    while start.elapsed() < DEADLINE {
        if check()? {
            return Ok(());
        }
        thread::sleep(Duration::from_millis(10));
    }
    bail!("{error}")
}
