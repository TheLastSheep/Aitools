//! Route one native index fixture through a transient real host without a launcher WebView.

use std::{
    io::{self, BufRead, BufReader, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::Instant,
};

use anyhow::{bail, ensure, Context};
use serde_json::{json, Value};

use crate::{
    indexed_panel::OwnedPanel,
    native_panel_loop,
    native_standby::Standby,
    resident_catalog::ResidentCatalog,
    transient_list_protocol::{
        self as wire, Event, Request, FEATURE, FILTER, PLUGIN, QUERY, ROW_TITLE,
    },
    visible_panel::Chrome,
};

pub fn run(
    executable: PathBuf,
    roots: Vec<PathBuf>,
    host_mode: &'static str,
) -> anyhow::Result<()> {
    let catalog = ResidentCatalog::load(roots)?;
    let entry = catalog
        .index
        .search_checked(QUERY)?
        .into_iter()
        .find(|hit| {
            hit.plugin_id == PLUGIN && hit.feature_code == FEATURE && hit.match_type == "exact"
        })
        .context("native index did not resolve the exact list fixture")?;
    let standby = Standby::prepare_interactive(Chrome::Borderless)?;
    native_panel_loop::run(standby.panel(), move |hidden| {
        run_session(&executable, host_mode, catalog.index.len(), hidden, || {
            Ok(Request::Enter {
                plugin: entry.plugin_id.clone(),
                feature: entry.feature_code.clone(),
                query: QUERY.to_owned(),
            })
        })
    })
}

pub fn run_session(
    executable: &Path,
    host_mode: &str,
    native_entries: usize,
    check_hidden: &dyn Fn() -> anyhow::Result<()>,
    mut selection: impl FnMut() -> anyhow::Result<Request>,
) -> anyhow::Result<()> {
    let mut control = io::stdin().lock();
    let mut out = io::stdout();
    check_hidden()?;
    emit(
        &mut out,
        &json!({"phase": "resident", "entries": native_entries}),
    )?;
    for generation in 0..2 {
        expect(&mut control, b"start\n")?;
        let request = selection()?;
        exercise(
            executable,
            host_mode,
            generation,
            native_entries,
            &request,
            &mut out,
            &mut control,
        )?;
        check_hidden()?;
        emit(
            &mut out,
            &json!({"phase": "reaped", "generation": generation}),
        )?;
    }
    expect(&mut control, b"quit\n")
}

pub(super) fn exercise(
    executable: &Path,
    host_mode: &str,
    generation: usize,
    native_entries: usize,
    entry: &Request,
    out: &mut impl Write,
    control: &mut impl BufRead,
) -> anyhow::Result<()> {
    let start = Instant::now();
    let mut worker = OwnedPanel(
        Command::new(executable)
            .arg(host_mode)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()?,
    );
    let mut req = worker
        .0
        .stdin
        .take()
        .context("worker missing request pipe")?;
    let mut events = BufReader::new(
        worker
            .0
            .stdout
            .take()
            .context("worker missing result pipe")?,
    );
    let Event::Ready { entries, persisted } = wire::read(&mut events)? else {
        bail!("worker did not report readiness")
    };
    let cold_ready_us = start.elapsed().as_micros();
    ensure!(
        entries == native_entries && persisted == (generation == 1),
        "worker state does not match the native catalog or profile generation"
    );
    let dispatch = Instant::now();
    wire::write(&mut req, entry)?;
    let Event::Entered { title } = wire::read(&mut events)? else {
        bail!("worker did not enter fixture")
    };
    ensure!(
        title == format!("SPLIT ENTER {generation}"),
        "fixture plugin storage did not persist the previous selection"
    );
    wire::write(
        &mut req,
        &Request::Filter {
            query: FILTER.to_owned(),
        },
    )?;
    let Event::Filtered { title } = wire::read(&mut events)? else {
        bail!("worker did not filter fixture rows")
    };
    ensure!(title == ROW_TITLE, "worker returned the wrong fixture row");
    wire::write(&mut req, &Request::SelectFirst {})?;
    let Event::Selected { message, retired } = wire::read(&mut events)? else {
        bail!("worker did not select fixture row")
    };
    ensure!(
        retired && message == format!("SPLIT SELECT {}", generation + 1),
        "selection did not confirm fixture payload and retirement"
    );
    emit(
        out,
        &json!({"phase": "selected", "generation": generation, "host_pid": worker.0.id(),
                      "cold_ready_us": cold_ready_us, "dispatch_us": dispatch.elapsed().as_micros()}),
    )?;
    // The observer samples active RSS at this barrier. No plugin session remains active.
    expect(control, b"close\n")?;
    wire::write(&mut req, &Request::Shutdown {})?;
    drop(req);
    ensure!(
        events.fill_buf()?.is_empty(),
        "unrequested worker output during shutdown"
    );
    ensure!(
        worker.0.wait()?.success(),
        "worker did not shut down normally"
    );
    Ok(())
}

pub(super) fn expect(from: &mut impl BufRead, expected: &[u8]) -> anyhow::Result<()> {
    use std::io::Read;
    let mut frame = Vec::new();
    from.take(16).read_until(b'\n', &mut frame)?;
    ensure!(frame == expected, "unexpected resident fixture command");
    Ok(())
}

pub(super) fn emit(to: &mut impl Write, event: &Value) -> anyhow::Result<()> {
    writeln!(to, "{event}")?;
    to.flush()?;
    Ok(())
}
