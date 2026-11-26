//! No-main host for one installed v1 list or none action.

use std::{
    io::{self, BufRead, Write},
    os::{fd::AsFd, unix::net::UnixStream},
};

use anyhow::{bail, ensure, Context};
use tauri::{AppHandle, Manager, Wry};
use tauri_plugin_aitools::{AitoolsState, NativeRoute, NativeSelection, NativeText};

use crate::{
    indexed_html_host::{await_guest, GuestLifetime, GuestStage},
    native_text_protocol::{ListCommand, TextEvent},
    transient_html_host::run,
    transient_list_protocol::{self as wire, Request},
};

pub fn ready(app: &AppHandle<Wry>) {
    run(app, |app| {
        serve(app, NativeRoute::TextOnly, GuestLifetime::Fixture)
    });
}

pub fn ready_automatic(app: &AppHandle<Wry>) {
    run(app, |app| {
        serve(app, NativeRoute::Automatic, GuestLifetime::Fixture)
    });
}

pub fn ready_preview(app: &AppHandle<Wry>) {
    run(app, |app| {
        let lease = UnixStream::from(io::stdin().as_fd().try_clone_to_owned()?);
        lease
            .peer_addr()
            .context("preview worker needs an owner socket")?;
        serve(app, NativeRoute::Automatic, GuestLifetime::Preview(lease))
    });
}

fn serve(app: &AppHandle<Wry>, route: NativeRoute, lifetime: GuestLifetime) -> anyhow::Result<()> {
    let mut input = io::stdin().lock();
    let mut output = io::stdout().lock();
    ensure!(app.webview_windows().is_empty(), "expected no WebViews");
    execute(app, route, lifetime, &mut input, &mut output)?;
    ensure!(app.webview_windows().is_empty(), "unexpected WebView");
    wire::write(&mut output, &TextEvent::Retired {})
}

fn execute(
    app: &AppHandle<Wry>,
    route: NativeRoute,
    lifetime: GuestLifetime,
    input: &mut impl BufRead,
    output: &mut impl Write,
) -> anyhow::Result<()> {
    let (plugin, feature, query, regex) = match wire::read(input)? {
        Request::Enter {
            plugin,
            feature,
            query,
        } => (plugin, feature, query, false),
        Request::EnterRegex {
            plugin,
            feature,
            query,
        } if matches!(lifetime, GuestLifetime::Preview(_)) => (plugin, feature, query, true),
        _ => bail!("expected a selected plugin row"),
    };
    let trace_id =
        std::env::var("AITOOLS_NATIVE_TEXT_TRACE_ID").context("missing native wake trace")?;
    let (owner, wake) = trace_id
        .strip_prefix("native-wake-")
        .and_then(|value| value.split_once('-'))
        .context("invalid native wake trace")?;
    ensure!(
        owner.parse::<u32>().is_ok() && wake.parse::<u64>().is_ok(),
        "invalid native wake trace"
    );
    let state = app.state::<AitoolsState>();
    let result = if regex {
        state
            .sessions
            .begin_companion_native_regex(&plugin, &feature, &query, &trace_id)
    } else {
        state
            .sessions
            .begin_companion_native_plugin(&plugin, &feature, &query, &trace_id, route)
    };
    match result.map_err(|_| anyhow::anyhow!("native text action rejected or failed"))? {
        NativeText::Window { label } => await_guest(app, &label, lifetime, |stage| {
            let event = match stage {
                GuestStage::Visible => TextEvent::Window {},
                GuestStage::Destroyed => TextEvent::Destroyed {},
            };
            wire::write(output, &event)
        }),
        NativeText::Complete { message } => wire::write(output, &TextEvent::Complete { message }),
        NativeText::List(mut list) => {
            loop {
                let (revision, titles) = list.snapshot();
                wire::write(output, &TextEvent::Rows { revision, titles })?;
                match wire::read(input)? {
                    ListCommand::Filter { query } => list
                        .filter(&query)
                        .map_err(|_| anyhow::anyhow!("native list filter failed"))?,
                    ListCommand::Select { revision, index } => {
                        if let NativeSelection::Complete { message } =
                            list.select(revision, index).map_err(|_| {
                                anyhow::anyhow!("native list selection rejected or failed")
                            })?
                        {
                            wire::write(output, &TextEvent::Complete { message })?;
                            break;
                        }
                    }
                    ListCommand::Close {} => break,
                }
            }
            list.close()
                .map_err(|_| anyhow::anyhow!("native list close failed"))
                .context("could not retire plugin list")
        }
    }
}
