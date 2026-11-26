//! Submit a native editor selection to the isolated visible HTML companion.

use std::{
    collections::HashSet,
    io::{self, BufRead, Read},
    path::PathBuf,
    sync::mpsc::{self, Receiver},
    time::Duration,
};

use anyhow::{bail, ensure, Context};
use dispatch2::{run_on_main, MainThreadBound};
use objc2::MainThreadMarker;
use serde_json::json;

use crate::{
    autonomous_replacement,
    transient_html_protocol::{FIRST, FIRST_QUERY, FIXTURE},
    transient_list_resident::{emit, expect},
};

#[path = "visible_html_session.rs"]
mod companion;
#[path = "visible_packaged_runtime.rs"]
mod packaged;
#[path = "visible_native_text_companion.rs"]
mod text_companion;

use super::{
    install_shortcut_handler, native_panel_loop, queue_presentation, timing,
    visible_editor_fixture::{
        check_hidden, install_with_dismissal, select_query, Policy, Submission, Target,
    },
    Chrome, Owner, ResidentCatalog, Visibility,
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum IndexedRoute {
    Html,
    Text,
    Automatic,
    Packaged,
}

impl IndexedRoute {
    pub fn from_flag(flag: &str) -> Option<Self> {
        match flag.strip_suffix("-successor").unwrap_or(flag) {
            "--transient-indexed-html" => Some(Self::Html),
            "--transient-indexed-text" => Some(Self::Text),
            "--transient-indexed-plugin" => Some(Self::Automatic),
            _ => None,
        }
    }

    fn successor_flag(self) -> &'static str {
        match self {
            Self::Html => "--transient-indexed-html-successor",
            Self::Text => "--transient-indexed-text-successor",
            Self::Automatic => "--transient-indexed-plugin-successor",
            Self::Packaged if super::full_launcher::user_profile() => "--user-native-successor",
            Self::Packaged => "--packaged-native-successor",
        }
    }

    fn worker_flag(self) -> Option<&'static str> {
        match self {
            Self::Html => None,
            Self::Text => Some("--exercise-indexed-text"),
            Self::Automatic => Some("--exercise-indexed-plugin"),
            Self::Packaged if super::full_launcher::user_profile() => Some("--user-indexed-plugin"),
            Self::Packaged => Some("--packaged-indexed-plugin"),
        }
    }
}

pub enum HtmlControl {
    HiddenFixture,
    LiveFixture,
    Indexed {
        generation: u32,
        socket: Option<PathBuf>,
        route: IndexedRoute,
    },
}

struct Session {
    executable: PathBuf,
    roots: Vec<PathBuf>,
    mode: HtmlControl,
}

pub fn run_html_fixture(
    executable: PathBuf,
    roots: Vec<PathBuf>,
    mode: HtmlControl,
) -> anyhow::Result<()> {
    let live_editor = !matches!(mode, HtmlControl::HiddenFixture);
    let (generation, socket) = match &mode {
        HtmlControl::Indexed {
            generation, socket, ..
        } => (*generation, socket.as_deref()),
        _ => (0, None),
    };
    let mtm = MainThreadMarker::new().context("HTML fixture needs the AppKit main thread")?;
    let (dismissed, dismissals) = mpsc::sync_channel(1);
    let route = match mode {
        HtmlControl::Indexed { route, .. } => Some(route),
        _ => None,
    };
    let text = route.and_then(IndexedRoute::worker_flag).is_some();
    let mut eligible_plugins = HashSet::new();
    let declared_alias_bytes =
        (route == Some(IndexedRoute::Packaged)).then_some(super::MAX_QUERY_BYTES);
    let catalog = ResidentCatalog::load_with(roots.clone(), declared_alias_bytes, |plugin| {
        let preload =
            plugin.v1.is_some() && plugin.preload.is_some() && plugin.wasm_entry.is_none();
        let html = plugin.main.is_some();
        let eligible = match route {
            Some(IndexedRoute::Html) => html,
            Some(IndexedRoute::Text) => preload,
            Some(IndexedRoute::Automatic) => preload || (html && plugin.wasm_entry.is_none()),
            Some(IndexedRoute::Packaged) => {
                preload
                    || (html
                        && plugin.wasm_entry.is_none()
                        && (plugin.v1.is_some() || plugin.preload.is_none()))
            }
            None => false,
        };
        if eligible {
            eligible_plugins.insert(plugin.id.clone());
        }
    })?;
    let chrome = if route == Some(IndexedRoute::Packaged)
        && std::env::var_os("AITOOLS_NATIVE_PREVIEW_BACKED").is_some_and(|value| value == "1")
    {
        Chrome::FrameControl
    } else if route == Some(IndexedRoute::Packaged)
        && std::env::var_os("AITOOLS_NATIVE_PREVIEW_WAKE_STAGES").is_some_and(|value| value == "1")
    {
        Chrome::DeferredTiming
    } else {
        Chrome::Borderless
    };
    let owner = Owner::prepare(
        mtm,
        catalog,
        dismissed,
        generation,
        socket.is_some(),
        chrome,
    )?;
    if route == Some(IndexedRoute::Packaged) {
        owner.standby.select_desktop_shortcut();
    }
    if live_editor {
        install_shortcut_handler(&owner, false)?;
    }
    let text_events = if text {
        let (view, changes) = super::native_text::NativeTextView::new();
        owner
            .native_text
            .set(view)
            .map_err(|_| anyhow::anyhow!("native text view already installed"))?;
        Some(changes)
    } else {
        None
    };
    let selected = install_with_dismissal(
        &owner,
        if route == Some(IndexedRoute::Packaged) {
            Policy::Packaged {
                plugins: eligible_plugins,
            }
        } else if text {
            Policy::IndexedText {
                preload_plugins: eligible_plugins,
            }
        } else if matches!(mode, HtmlControl::Indexed { .. }) {
            Policy::IndexedPlugin {
                html_plugins: eligible_plugins,
            }
        } else {
            Policy::Exact(Target {
                plugin: FIXTURE,
                feature: FIRST,
                query: FIRST_QUERY,
            })
        },
        live_editor && !text,
    )?;
    // An indexed successor is already registered when it signals ready, but
    // its main-thread visibility state cannot present until commit arrives.
    owner.standby.claim_shortcut()?;
    let entries = owner.catalog.index.len();
    let _loop_witness = matches!(chrome, Chrome::DeferredTiming)
        .then(|| timing::LoopWitness::prepare(mtm, chrome))
        .transpose()?;
    let quit = native_panel_loop::run_with_appkit(owner.as_ref(), move |owner| {
        let mut output = io::stdout();
        if let HtmlControl::Indexed {
            socket: Some(path), ..
        } = &mode
        {
            let timing = autonomous_replacement::await_commit(path, false, || Ok(()))?;
            super::full_launcher::record_committed_owner()?;
            run_on_main(|mtm| check_hidden(owner.get(mtm)))?;
            emit(
                &mut output,
                &json!({"phase": "successor", "owner_pid": std::process::id(),
                "entries": entries, "warm_us": timing.warm_us, "transfer_with_observer_us": timing.transfer_us}),
            )?;
            run_on_main(|mtm| {
                let owner = owner.get(mtm);
                if owner.transition(Visibility::commit) {
                    queue_presentation(owner);
                }
            });
        } else {
            run_on_main(|mtm| check_hidden(owner.get(mtm)))?;
            emit(
                &mut output,
                &json!({"phase": "resident", "entries": entries}),
            )?;
        }
        if route == Some(IndexedRoute::Packaged) {
            let changes = text_events.context("missing packaged editor events")?;
            return packaged::run(
                owner,
                selected,
                changes,
                dismissals,
                Session {
                    executable,
                    roots,
                    mode,
                },
            );
        }
        run_sessions(
            owner,
            selected,
            text_events,
            Session {
                executable,
                roots,
                mode,
            },
            entries,
        )
    })?;
    if quit {
        emit(
            &mut io::stdout(),
            &json!({"phase": "successor_exited_loop", "owner_pid": std::process::id()}),
        )?;
    }
    Ok(())
}

fn run_sessions(
    owner: MainThreadBound<&Owner>,
    selected: Receiver<Submission>,
    text_events: Option<Receiver<()>>,
    session: Session,
    entries: usize,
) -> anyhow::Result<bool> {
    let mut input = io::stdin().lock();
    let mut output = io::stdout();
    let indexed = matches!(session.mode, HtmlControl::Indexed { .. });
    let live_editor = !matches!(session.mode, HtmlControl::HiddenFixture);
    let unheld = matches!(
        session.mode,
        HtmlControl::Indexed {
            route: IndexedRoute::Automatic,
            ..
        }
    ) && std::env::var_os("AITOOLS_FIXTURE_UNHELD_HANDOFF").is_some_and(|v| v == "1");
    let mut control = Vec::with_capacity(16);
    loop {
        control.clear();
        (&mut input).take(16).read_until(b'\n', &mut control)?;
        match control.as_slice() {
            b"quit\n" if indexed => return Ok(true),
            b"start\n" => (),
            _ => bail!("unexpected HTML resident fixture command"),
        }
        let submission = if live_editor {
            run_on_main(|mtm| {
                if let Some(selection) = owner.get(mtm).fixture_selection.get() {
                    selection.rearm();
                }
            });
            emit(&mut output, &json!({"phase": "editor-armed"}))?;
            let request = selected.recv_timeout(Duration::from_secs(30))?;
            if text_events.is_none() {
                run_on_main(|mtm| check_hidden(owner.get(mtm)))?;
            }
            request
        } else {
            select_query(&owner, &selected, FIRST_QUERY)?
        };
        let (request, wake) = submission.into_plugin()?;
        if let Some(changes) = &text_events {
            let HtmlControl::Indexed { route, .. } = session.mode else {
                bail!("native text view without an indexed route");
            };
            let flag = route.worker_flag().context("missing text worker route")?;
            text_companion::run(
                text_companion::Worker {
                    executable: &session.executable,
                    flag,
                },
                &request,
                &owner,
                changes,
                wake,
                &mut output,
            )?;
        } else {
            let retirement = companion::run(
                &session.executable,
                indexed,
                &request,
                entries,
                &mut input,
                &mut output,
            )?;
            if !indexed {
                run_on_main(|mtm| check_hidden(owner.get(mtm)))?;
            }
            let result = match retirement {
                companion::Retirement::Normal => json!({"phase": "reaped"}),
                companion::Retirement::Signaled(signal) => {
                    json!({"phase": "host-failed", "signal": signal})
                }
            };
            emit(&mut output, &result)?;
        }
        if !unheld {
            expect(&mut input, b"rotate\n")?;
        }
        let (mode, generation, args) = match &session.mode {
            HtmlControl::Indexed {
                generation, route, ..
            } => (
                route.successor_flag(),
                *generation,
                std::iter::once(session.executable.clone())
                    .chain(session.roots.iter().cloned())
                    .collect(),
            ),
            _ => ("--transient-html-successor", 0, session.roots.clone()),
        };
        let committed = autonomous_replacement::replace(
            mode,
            &args,
            generation,
            false,
            || {
                // For indexed sessions this barrier is *after* the successor's
                // claim ACK, while the incumbent still owns the shortcut.
                if !unheld {
                    emit(
                        &mut output,
                        &json!({"phase": if indexed { "claimed" } else { "prewarm" }}),
                    )?;
                    expect(&mut input, b"transfer\n")?;
                }
                run_on_main(|mtm| {
                    let owner = owner.get(mtm);
                    if indexed {
                        owner.release_at_epoch(wake)
                    } else {
                        owner.release_if_idle()
                    }
                })
            },
            || run_on_main(|mtm| owner.get(mtm).reclaim()),
            autonomous_replacement::Transfer {
                claim_first: indexed,
                observe: None,
            },
        )?;
        if committed {
            return Ok(false);
        }
        ensure!(indexed, "HTML owner did not commit the replacement");
        emit(&mut output, &json!({"phase": "retained"}))?;
    }
}

/// Prewarm the same catalog and acquire only after the used owner is released.
pub fn run_html_successor(socket: PathBuf, roots: Vec<PathBuf>) -> anyhow::Result<()> {
    let mtm = MainThreadMarker::new().context("HTML successor needs the AppKit main thread")?;
    let (dismissed, _events) = mpsc::sync_channel(1);
    let owner = Owner::prepare(
        mtm,
        ResidentCatalog::load(roots)?,
        dismissed,
        1,
        true,
        Chrome::Borderless,
    )?;
    let entries = owner.catalog.index.len();
    native_panel_loop::run_with_appkit(owner.as_ref(), move |owner| {
        let timing = autonomous_replacement::await_commit(&socket, false, || {
            run_on_main(|mtm| owner.get(mtm).standby.claim_shortcut())
        })?;
        run_on_main(|mtm| check_hidden(owner.get(mtm)))?;
        emit(
            &mut io::stdout(),
            &json!({"phase": "successor", "owner_pid": std::process::id(),
            "entries": entries, "warm_us": timing.warm_us, "transfer_with_observer_us": timing.transfer_us}),
        )?;
        expect(&mut io::stdin().lock(), b"quit\n")
    })?;
    emit(
        &mut io::stdout(),
        &json!({"phase": "successor_exited_loop"}),
    )
}
