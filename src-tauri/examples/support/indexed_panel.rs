//! Hosts the panel's private line protocol and reclaims the child at dismissal.

use std::io::{self, BufRead, BufReader, Read, Write};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::Instant;

use aitools_core::FeatureSearchIndex;
use anyhow::{bail, ensure, Context};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::{
    panel_handoff::{self, Handoff},
    resident_catalog::ResidentCatalog,
};

const MAX_FRAME: u64 = 4096;
const MAX_QUERY_BYTES: usize = 1024;
const MAX_ROWS: usize = 8;

#[derive(Debug, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case", deny_unknown_fields)]
enum PanelEvent {
    Ready,
    HostReady { persisted: bool, entries: usize },
    Query { text: String },
    Rendered { found_fixture: bool },
}

fn read_frame(input: &mut impl BufRead) -> anyhow::Result<Option<Vec<u8>>> {
    let mut frame = Vec::new();
    input.take(MAX_FRAME + 1).read_until(b'\n', &mut frame)?;
    if frame.is_empty() {
        return Ok(None);
    }
    ensure!(frame.len() as u64 <= MAX_FRAME, "panel frame above limit");
    ensure!(frame.pop() == Some(b'\n'), "incomplete panel frame");
    Ok(Some(frame))
}

fn write_json(mut target: impl Write, value: &Value) -> anyhow::Result<()> {
    serde_json::to_writer(&mut target, value)?;
    writeln!(target)?;
    target.flush()?;
    Ok(())
}

fn rows(index: &FeatureSearchIndex, text: &str) -> anyhow::Result<Vec<Value>> {
    let text = text.trim();
    ensure!(text.len() <= MAX_QUERY_BYTES, "panel query above limit");
    if text.is_empty() {
        return Ok(Vec::new());
    }
    Ok(index
        .search_checked(text)?
        .into_iter()
        .filter_map(|hit| {
            let meta = index.feature_meta(&hit.plugin_id, &hit.feature_code)?;
            Some(json!({ "plugin": hit.plugin_id, "label": meta.label }))
        })
        .take(MAX_ROWS)
        .collect())
}

// Reap a failed/abandoned diagnostic without affecting any other process.
pub(super) struct OwnedPanel(pub(super) Child);

impl Drop for OwnedPanel {
    fn drop(&mut self) {
        if matches!(self.0.try_wait(), Ok(None)) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
}

pub fn run() -> anyhow::Result<()> {
    let mut args = std::env::args_os().skip(1);
    let executable = args.next().context("supply the compiled Swift panel")?;
    let mode = args
        .next()
        .context("supply --exercise, --standby, --standby-loop, --standby-handoff, --standby-host, or --live")?;
    let child_mode = if mode == "--exercise" {
        "--exercise"
    } else if mode == "--standby" || mode == "--standby-loop" {
        "--exercise-editor"
    } else if mode == "--standby-handoff" {
        "--exercise-handoff"
    } else if mode == "--standby-host" {
        "--exercise-host"
    } else if mode == "--live" {
        "--live"
    } else {
        bail!("invalid panel mode");
    };
    let catalog = ResidentCatalog::load(args.map(Into::into).collect())?;
    let executable = Path::new(&executable);
    if mode == "--standby-loop" || mode == "--standby-handoff" || mode == "--standby-host" {
        let standby = crate::native_standby::Standby::prepare()?;
        return crate::native_panel_loop::run(standby.panel(), move |verify_hidden| {
            serve(executable, child_mode, catalog, verify_hidden)
        });
    }
    let standby = (mode == "--standby")
        .then(crate::native_standby::Standby::prepare)
        .transpose()?;
    serve(executable, child_mode, catalog, || match &standby {
        Some(standby) => standby.check_hidden(),
        None => Ok(()),
    })
}

fn serve(
    executable: &Path,
    child_mode: &str,
    catalog: ResidentCatalog,
    check_hidden: impl Fn() -> anyhow::Result<()>,
) -> anyhow::Result<()> {
    check_hidden()?;
    write_json(
        io::stdout().lock(),
        &json!({
            "phase": "resident_ready", "apps": catalog.app_count,
            "plugins": catalog.plugin_count, "entries": catalog.index.len(),
        }),
    )?;
    let mut commands = io::stdin().lock();
    while let Some(command) = read_frame(&mut commands)? {
        match command.as_slice() {
            b"open" => {
                show_panel(executable, child_mode, &catalog.index, &mut commands)?;
                check_hidden()?;
                write_json(io::stdout().lock(), &json!({ "phase": "panel_closed" }))?;
            }
            b"quit" => break,
            _ => bail!("unexpected experiment command"),
        }
    }
    Ok(())
}

fn show_panel(
    executable: &Path,
    child_mode: &str,
    index: &FeatureSearchIndex,
    commands: &mut impl BufRead,
) -> anyhow::Result<()> {
    let exercise = child_mode != "--live";
    let started = Instant::now();
    let mut panel = OwnedPanel(
        Command::new(executable)
            .arg(child_mode)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()?,
    );
    let mut replies = panel.0.stdin.take().context("missing panel input")?;
    let mut events = BufReader::new(panel.0.stdout.take().context("missing panel output")?);
    let elapsed_ms = || started.elapsed().as_secs_f64() * 1000.0;
    if child_mode == "--exercise-host" {
        let ready = read_frame(&mut events)?.context("transient host exited before readiness")?;
        let PanelEvent::HostReady { persisted, entries } = serde_json::from_slice(&ready)? else {
            bail!("missing transient host readiness");
        };
        write_json(
            io::stdout().lock(),
            &json!({
                "phase": "host_ready", "persisted": persisted, "entries": entries,
                "host_pid": panel.0.id(), "elapsed_ms": elapsed_ms(),
            }),
        )?;
        ensure!(
            read_frame(commands)?.as_deref() == Some(b"close"),
            "expected host close"
        );
        write_json(&mut replies, &json!({ "close": true }))?;
        ensure!(
            read_frame(&mut events)?.is_none(),
            "unexpected host event after close"
        );
        ensure!(
            panel.0.wait()?.success(),
            "transient host failed to exit cleanly"
        );
        return Ok(());
    }
    let handoff = child_mode == "--exercise-handoff";
    let mut seed = if handoff {
        write_json(io::stdout().lock(), &json!({ "phase": "editor_waiting" }))?;
        match panel_handoff::collect(|| read_frame(commands))? {
            Handoff::Prepared(text) => {
                write_json(&mut replies, &json!({ "prepare": true }))?;
                Some(text)
            }
            Handoff::Cancelled => {
                write_json(&mut replies, &json!({ "close": true }))?;
                ensure!(
                    read_frame(&mut events)?.is_none(),
                    "cancelled child emitted an event"
                );
                ensure!(panel.0.wait()?.success(), "cancelled child failed to exit");
                return Ok(());
            }
        }
    } else {
        None
    };
    let ready = read_frame(&mut events)?.context("panel closed before readiness")?;
    ensure!(
        matches!(serde_json::from_slice(&ready)?, PanelEvent::Ready),
        "missing panel readiness"
    );
    write_json(
        io::stdout().lock(),
        &json!({
            "phase": "panel_ready", "panel_pid": panel.0.id(), "elapsed_ms": elapsed_ms(),
        }),
    )?;
    if let Some(text) = &seed {
        write_json(&mut replies, &json!({ "seed": text }))?;
    }
    let mut exercised = false;
    while let Some(frame) = read_frame(&mut events)? {
        match serde_json::from_slice(&frame)? {
            PanelEvent::Query { text } => {
                if handoff {
                    let expected = seed.take().context("duplicate editor handoff query")?;
                    ensure!(
                        text == expected,
                        "editor handoff changed the committed text"
                    );
                }
                write_json(&mut replies, &json!({ "rows": rows(index, &text)? }))?
            }
            PanelEvent::Rendered { found_fixture } if exercise && !exercised => {
                ensure!(
                    seed.is_none(),
                    "editor rendered without the committed text query"
                );
                ensure!(found_fixture, "native rows missed the json-codec fixture");
                exercised = true;
                write_json(
                    io::stdout().lock(),
                    &json!({ "phase": "fixture_rendered", "elapsed_ms": elapsed_ms() }),
                )?;
                ensure!(
                    read_frame(commands)?.as_deref() == Some(b"close"),
                    "expected close"
                );
                write_json(&mut replies, &json!({ "close": true }))?;
            }
            _ => bail!("out-of-order panel event"),
        }
    }
    ensure!(
        !exercise || exercised,
        "panel never applied the fixture result"
    );
    ensure!(panel.0.wait()?.success(), "panel exited with an error");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn indexed_panel_frames_are_bounded_and_complete() {
        assert_eq!(
            read_frame(&mut Cursor::new(b"open\n")).unwrap(),
            Some(b"open".to_vec())
        );
        assert_eq!(read_frame(&mut Cursor::new(b"")).unwrap(), None);
        assert!(read_frame(&mut Cursor::new(b"open")).is_err());
        let too_large = vec![b'x'; MAX_FRAME as usize + 1];
        assert!(read_frame(&mut Cursor::new(too_large)).is_err());
    }
}
