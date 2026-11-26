//! Transfer a rendered AppKit search hit to the existing split-list driver.

use std::{
    path::PathBuf,
    sync::mpsc::{self, Receiver},
};

use anyhow::Context;
use dispatch2::{run_on_main, MainThreadBound};
use objc2::MainThreadMarker;

use crate::{
    transient_list_protocol::{Request, FEATURE, PLUGIN, QUERY},
    transient_list_resident,
};

use super::{
    native_panel_loop,
    visible_editor_fixture::{check_hidden, install, select_query, Submission, Target},
    Chrome, Owner, ResidentCatalog,
};

const LIST_TARGET: Target = Target {
    plugin: PLUGIN,
    feature: FEATURE,
    query: QUERY,
};

#[path = "visible_list_rotation.rs"]
mod rotation;

pub struct Rotation {
    pub generation: u32,
    pub socket: Option<PathBuf>,
}

pub fn run_list_fixture(
    executable: PathBuf,
    roots: Vec<PathBuf>,
    rotate: Option<Rotation>,
) -> anyhow::Result<()> {
    let mtm = MainThreadMarker::new().context("editor fixture requires the main thread")?;
    let catalog = ResidentCatalog::load(roots.clone())?;
    let (dismissed, _retirements) = mpsc::sync_channel(1);
    let owner = Owner::prepare(mtm, catalog, dismissed, 0, false, Chrome::Borderless)?;
    let selected = install(&owner, LIST_TARGET)?;
    let entries = owner.catalog.index.len();
    if rotate
        .as_ref()
        .is_some_and(|option| option.socket.is_none())
    {
        owner.standby.claim_shortcut()?;
    }
    native_panel_loop::run_with_appkit(owner.as_ref(), move |owner| match rotate {
        Some(options) => rotation::run(owner, selected, executable, roots, options),
        None => transient_list_resident::run_session(
            &executable,
            "--exercise-list-no-webview",
            entries,
            &|| run_on_main(|mtm| check_hidden(owner.get(mtm))),
            || select(&owner, &selected),
        ),
    })
}

fn select(
    owner: &MainThreadBound<&Owner>,
    selected: &Receiver<Submission>,
) -> anyhow::Result<Request> {
    Ok(select_query(owner, selected, QUERY)?.into_plugin()?.0)
}
