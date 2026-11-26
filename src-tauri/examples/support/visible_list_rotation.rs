//! Retire the AppKit editor owner only after the no-main list host was reaped.

use std::{io, path::PathBuf, sync::mpsc::Receiver};

use anyhow::{ensure, Context};
use dispatch2::{run_on_main, MainThreadBound};
use serde_json::json;

use crate::{
    autonomous_replacement::{self, Timing},
    transient_list_resident::{emit, exercise, expect},
};

use super::{check_hidden, select, Owner, Rotation, Submission};

pub(super) fn run(
    owner: MainThreadBound<&Owner>,
    selected: Receiver<Submission>,
    executable: PathBuf,
    roots: Vec<PathBuf>,
    Rotation { generation, socket }: Rotation,
) -> anyhow::Result<()> {
    let timing = match socket {
        Some(path) => autonomous_replacement::await_commit(&path, false, || {
            run_on_main(|mtm| owner.get(mtm).standby.claim_shortcut())
        })?,
        None => Timing {
            warm_us: 0,
            transfer_us: 0,
        },
    };
    let entries = run_on_main(|mtm| {
        let owner = owner.get(mtm);
        check_hidden(owner)?;
        Ok::<_, anyhow::Error>(owner.catalog.index.len())
    })?;
    let pid = std::process::id();
    let mut out = io::stdout();
    emit(
        &mut out,
        &json!({"phase": "owner_ready", "generation": generation,
        "owner_pid": pid, "entries": entries, "warm_us": timing.warm_us,
        "transfer_us": timing.transfer_us}),
    )?;
    let mut control = io::stdin().lock();
    if generation == 2 {
        return expect(&mut control, b"quit\n");
    }
    ensure!(generation < 2, "unsupported fixture generation");
    expect(&mut control, b"start\n")?;
    let request = select(&owner, &selected)?;
    exercise(
        &executable,
        "--exercise-list-no-webview",
        usize::try_from(generation)?,
        entries,
        &request,
        &mut out,
        &mut control,
    )?;
    run_on_main(|mtm| check_hidden(owner.get(mtm)))?;
    emit(
        &mut out,
        &json!({"phase": "reaped", "generation": generation}),
    )?;
    expect(&mut control, b"rotate\n")?;
    let mut successor_args = vec![executable];
    successor_args.extend(roots);
    let rotated = autonomous_replacement::replace(
        "--transient-list-successor",
        &successor_args,
        generation,
        false,
        || {
            // The successor has bound its AppKit/catalog state but has not yet
            // claimed registration. Give the observer one bounded overlap sample.
            emit(
                &mut out,
                &json!({"phase": "owner_prewarm", "generation": generation}),
            )?;
            expect(&mut control, b"transfer\n")
                .context("observer did not confirm prewarm sample")?;
            run_on_main(|mtm| owner.get(mtm).release_if_idle())
        },
        || run_on_main(|mtm| owner.get(mtm).reclaim()),
        autonomous_replacement::Transfer::default(),
    )?;
    ensure!(rotated, "editor owner retained after failed handoff");
    Ok(())
}
