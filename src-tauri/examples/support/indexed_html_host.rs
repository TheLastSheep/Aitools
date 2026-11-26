//! No-main host for one selected installed HTML plugin. The pipe is not guest IPC.

use std::{
    io,
    os::unix::net::UnixStream,
    sync::mpsc,
    time::{Duration, Instant},
};

use anyhow::{bail, ensure, Context};
use tauri::{AppHandle, Manager, WindowEvent, Wry};
use tauri_plugin_aitools::{session::LaunchResult, AitoolsState};

use crate::{
    preview_guest_lease::{self, GuestEnd},
    transient_html_host::{await_condition, run},
    transient_html_protocol::HtmlEvent,
    transient_list_protocol::{self as wire, Request},
};

pub fn ready(app: &AppHandle<Wry>) {
    run(app, serve);
}

fn serve(app: &AppHandle<Wry>) -> anyhow::Result<()> {
    ensure!(app.get_webview_window("main").is_none());
    let state = app.state::<AitoolsState>();
    let entries = state
        .search_index
        .read()
        .map_err(|_| anyhow::anyhow!("host index unavailable"))?
        .len();
    let Request::Enter {
        plugin,
        feature,
        query,
    } = wire::read(&mut io::stdin().lock())?
    else {
        bail!("expected a selected plugin row");
    };
    let trace_id = format!("indexed-html-{}", std::process::id());
    let started = Instant::now();
    let LaunchResult::OpenedWindow {
        plugin_id,
        window_label,
        ..
    } = state
        .sessions
        .launch_companion_html_alias(&plugin, &feature, &query, &trace_id)?
    else {
        bail!("selected feature did not open an HTML guest");
    };
    ensure!(plugin_id == plugin, "unexpected guest identity");
    let mut output = io::stdout().lock();
    await_guest(app, &window_label, GuestLifetime::Fixture, |_| {
        wire::write(
            &mut output,
            &HtmlEvent::IndexedOpened {
                first_us: u64::try_from(started.elapsed().as_micros())?,
                entries,
            },
        )
    })?;
    wire::write(&mut output, &HtmlEvent::Retired {})
}

pub(super) enum GuestStage {
    Visible,
    Destroyed,
}

pub(super) enum GuestLifetime {
    Fixture,
    Preview(UnixStream),
}

pub(super) fn await_guest(
    app: &AppHandle<Wry>,
    window_label: &str,
    lifetime: GuestLifetime,
    mut acknowledge: impl FnMut(GuestStage) -> anyhow::Result<()>,
) -> anyhow::Result<()> {
    let window = app
        .get_webview_window(window_label)
        .context("missing selected guest")?;
    let (destroyed, closed) = mpsc::sync_channel(1);
    let exact_destroyed = destroyed.clone();
    window.on_window_event(move |event| {
        if matches!(event, WindowEvent::Destroyed) {
            let _ = exact_destroyed.try_send(GuestEnd::Destroyed);
        }
    });
    await_condition(
        || Ok(window.is_visible()?),
        "selected guest did not become visible",
    )?;
    acknowledge(GuestStage::Visible)?;
    match lifetime {
        GuestLifetime::Fixture => {
            closed
                .recv_timeout(Duration::from_secs(60))
                .context("no guest window close")?;
        }
        GuestLifetime::Preview(lease) => {
            preview_guest_lease::wait(lease, &closed, destroyed)?;
            acknowledge(GuestStage::Destroyed)?;
        }
    }
    await_condition(
        || Ok(app.get_webview_window(window_label).is_none()),
        "destroyed guest still registered",
    )?;
    ensure!(app.get_webview_window("main").is_none());
    Ok(())
}
