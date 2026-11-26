//! Parked controller for the bundled native preview, driven only by actual UI activity.

use std::{
    io,
    sync::mpsc::{Receiver, TryRecvError},
    thread,
};

use anyhow::{bail, Context};
use dispatch2::{run_on_main, MainThreadBound};
use serde_json::json;

use super::{
    autonomous_replacement::{self, Transfer},
    emit, text_companion, HtmlControl, IndexedRoute, Owner, Session, Submission, Visibility,
};

use super::super::{app_search::AppSearch, visible_editor_fixture::Action};

pub(super) fn run(
    owner: MainThreadBound<&Owner>,
    selected: Receiver<Submission>,
    changed: Receiver<()>,
    dismissed: Receiver<()>,
    session: Session,
) -> anyhow::Result<bool> {
    let HtmlControl::Indexed {
        generation,
        route: IndexedRoute::Packaged,
        ..
    } = session.mode
    else {
        bail!("missing packaged indexed route");
    };
    let controller = thread::current();
    let index = run_on_main(|mtm| {
        let owner = owner.get(mtm);
        let _ = owner.preview_thread.set(controller);
        owner.catalog.index.clone()
    });
    let mut output = io::stdout();
    let worker = IndexedRoute::Packaged
        .worker_flag()
        .context("missing packaged worker flag")?;
    let mut apps = AppSearch::default();
    loop {
        let wake = match selected.try_recv() {
            Ok(Submission { action, wake }) => {
                match action {
                    Action::Plugin(request) => text_companion::run(
                        text_companion::Worker {
                            executable: &session.executable,
                            flag: worker,
                        },
                        &request,
                        &owner,
                        &changed,
                        wake,
                        &mut output,
                    )?,
                    Action::Application(target) => {
                        let trace_id = format!("native-wake-{}-{wake}", std::process::id());
                        let _span = tracing::info_span!("native_app_launch", %trace_id, plugin_id = "system-apps").entered();
                        let launched = target.launch(|| {
                            run_on_main(|mtm| {
                                let owner = owner.get(mtm);
                                owner.wake_number.get() == wake
                                    && owner.phase.get() == Visibility::Idle
                            })
                        });
                        let phase = if launched {
                            "application-launched"
                        } else {
                            "application-unavailable"
                        };
                        emit(&mut output, &json!({"phase": phase}))?;
                    }
                }
                let _ = dismissed.try_recv();
                wake
            }
            Err(TryRecvError::Disconnected) => bail!("packaged owner disappeared"),
            Err(TryRecvError::Empty) => {
                if dismissed.try_recv().is_err() {
                    let query = run_on_main(|mtm| {
                        let owner = owner.get(mtm);
                        if owner.phase.get() != Visibility::Open {
                            return None;
                        }
                        owner.fixture_selection.get()?.take_app_query()
                    });
                    if let Some(query) = query {
                        let regex = index.search_text_content(&query.editor).unwrap_or_default();
                        let apps = apps.complete(&query);
                        run_on_main(|mtm| {
                            owner.get(mtm).apply_background_results(&query, regex, apps)
                        });
                        continue;
                    }
                    thread::park();
                    continue;
                }
                let epoch = run_on_main(|mtm| {
                    let owner = owner.get(mtm);
                    (owner.phase.get() == Visibility::Idle)
                        .then(|| owner.retirement_epoch.get())
                        .flatten()
                });
                let Some(epoch) = epoch else {
                    continue;
                };
                epoch
            }
        };
        if autonomous_replacement::replace(
            IndexedRoute::Packaged.successor_flag(),
            &[],
            generation,
            false,
            || run_on_main(|mtm| owner.get(mtm).release_at_epoch(wake)),
            || run_on_main(|mtm| owner.get(mtm).reclaim()),
            Transfer {
                claim_first: true,
                observe: None,
            },
        )? {
            return Ok(false);
        }
        run_on_main(|mtm| {
            if let Some(selection) = owner.get(mtm).fixture_selection.get() {
                selection.rearm();
            }
        });
        emit(&mut output, &json!({"phase": "retained"}))?;
    }
}
