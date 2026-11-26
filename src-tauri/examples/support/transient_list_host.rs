//! Trusted one-session fixture running in the real transient desktop host.

use std::io;

use anyhow::{bail, ensure, Context};
use tauri::{AppHandle, Manager, Wry};
use tauri_plugin_aitools::{session::LaunchResult, AitoolsState, PluginError};

use crate::transient_list_protocol::{
    self as wire, Event, Request, FEATURE, FILTER, PLUGIN, QUERY, ROW_TITLE,
};

#[derive(Clone, Copy)]
pub enum MainSurface {
    Hidden,
    Absent,
}

impl MainSurface {
    pub fn verify(self, app: &AppHandle<Wry>) -> anyhow::Result<()> {
        let main = app.get_webview_window("main");
        match self {
            Self::Hidden => ensure!(
                !main.context("main webview missing")?.is_visible()?,
                "main webview must remain hidden"
            ),
            Self::Absent => ensure!(main.is_none(), "no-main profile created a launcher WebView"),
        }
        Ok(())
    }
}

pub fn serve(
    app: &AppHandle<Wry>,
    persisted: bool,
    entries: usize,
    surface: MainSurface,
) -> anyhow::Result<()> {
    let mut from = io::stdin().lock();
    let mut to = io::stdout().lock();
    let state = app.state::<AitoolsState>();
    ensure!(
        state.mounts.get_root(PLUGIN).is_some(),
        "list fixture is not mounted"
    );
    wire::write(&mut to, &Event::Ready { entries, persisted })?;

    let Request::Enter {
        plugin,
        feature,
        query,
    } = wire::read(&mut from)?
    else {
        bail!("expected one list fixture entry");
    };
    ensure!(
        plugin == PLUGIN && feature == FEATURE && query == QUERY,
        "target is outside the fixture"
    );
    let trace = format!("split-list-{}", std::process::id());
    let _span =
        tracing::info_span!("split_list_fixture", trace_id = %trace, plugin_id = %plugin).entered();
    let result = state
        .sessions
        .launch_companion_text(&plugin, &feature, &query, &trace)?;
    let LaunchResult::ListMode {
        session_id,
        items,
        plugin_id,
        feature_code,
        ..
    } = result
    else {
        bail!("fixture did not start in list mode");
    };
    ensure!(
        plugin_id == plugin && feature_code == feature && items.len() == 1,
        "unexpected entry identity or rows"
    );
    let [item] = items.as_slice() else {
        bail!("expected one entry item")
    };
    ensure!(
        item.title == "SPLIT ENTER 0" || item.title == "SPLIT ENTER 1",
        "invalid entry result"
    );
    wire::write(
        &mut to,
        &Event::Entered {
            title: item.title.clone(),
        },
    )?;

    ensure!(
        matches!(wire::read(&mut from)?, Request::Filter { query } if query == FILTER),
        "expected fixture filter"
    );
    let filtered = state
        .sessions
        .search_list_mode(&session_id, &plugin, &feature, FILTER, None)?;
    let [row] = filtered.items.as_slice() else {
        bail!("expected one filtered item")
    };
    ensure!(
        filtered.session_id == session_id && row.title == ROW_TITLE,
        "unexpected filtered row"
    );
    wire::write(
        &mut to,
        &Event::Filtered {
            title: row.title.clone(),
        },
    )?;

    ensure!(
        matches!(wire::read(&mut from)?, Request::SelectFirst {}),
        "expected selection after filter"
    );
    let selected = state.sessions.select_list_item(
        &session_id,
        &plugin,
        &feature,
        serde_json::to_value(row)?,
        0,
    )?;
    let message = selected
        .message
        .context("fixture did not report selection")?;
    ensure!(
        selected.ok && selected.out_plugin == Some(true) && selected.items.is_none(),
        "fixture did not exit list mode"
    );
    let retired = matches!(
        state
            .sessions
            .search_list_mode(&session_id, &plugin, &feature, FILTER, None),
        Err(PluginError::NotFound(_))
    );
    ensure!(retired, "old session remained resolvable after selection");
    wire::write(&mut to, &Event::Selected { message, retired })?;

    ensure!(
        matches!(wire::read(&mut from)?, Request::Shutdown {}),
        "expected graceful shutdown"
    );
    // WebView UI is not needed to exercise this list fixture. Window queries
    // run off the AppKit thread while Tauri's event loop remains live.
    surface.verify(app)
}
