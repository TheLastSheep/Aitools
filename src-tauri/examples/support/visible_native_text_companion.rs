//! Own the diagnostic child and serialize UI-driven requests off the AppKit thread.

use std::{
    io::{BufRead, BufReader, Write},
    os::{fd::OwnedFd, unix::net::UnixStream},
    path::Path,
    process::{Command, Stdio},
    sync::mpsc::Receiver,
    time::Duration,
};

use anyhow::{bail, ensure, Context};
use dispatch2::{run_on_main, MainThreadBound};
use serde_json::json;

use crate::{
    indexed_panel::OwnedPanel,
    native_text_protocol::{ListCommand, TextEvent},
    transient_list_protocol::{self as wire, Request},
    transient_list_resident::emit,
    visible_owner::{native_text::active_for, Owner},
};

use super::companion::reap_after_eof;

const IO_DEADLINE: Duration = Duration::from_secs(12);
const IDLE_DEADLINE: Duration = Duration::from_secs(300);

enum EditorCommand {
    Wait,
    Send(ListCommand),
    Closed,
}

pub(super) struct Worker<'a> {
    pub executable: &'a Path,
    pub flag: &'static str,
}

pub(super) fn run(
    worker: Worker<'_>,
    request: &Request,
    owner: &MainThreadBound<&Owner>,
    changed: &Receiver<()>,
    wake: u64,
    output: &mut impl Write,
) -> anyhow::Result<()> {
    let result = exchange(worker, request, owner, changed, wake, output);
    if let Err(error) = &result {
        // No raw plugin exception or result content is logged.
        eprintln!("Native text companion failed: {error:#}");
        apply(
            owner,
            wake,
            TextEvent::Complete {
                message: Some("Plugin execution did not complete".into()),
            },
        );
    }
    // A completed result stays visible until dismissal. Never release the
    // shortcut while this wake is active or after a different wake took over.
    while matches!(
        editor_command(owner, wake),
        EditorCommand::Wait | EditorCommand::Send(_)
    ) {
        if changed.recv_timeout(IDLE_DEADLINE).is_err() {
            run_on_main(|mtm| {
                let owner = owner.get(mtm);
                if active_for(owner, wake) {
                    owner.hide();
                }
            });
            break;
        }
    }
    emit(
        output,
        &json!({"phase": if result.is_ok() {"reaped"} else {"host-failed"}}),
    )
}

fn exchange(
    worker: Worker<'_>,
    request: &Request,
    owner: &MainThreadBound<&Owner>,
    changed: &Receiver<()>,
    wake: u64,
    output: &mut impl Write,
) -> anyhow::Result<()> {
    // A socket pair gives private stdio and bounded I/O without a reader thread
    // or exposing an endpoint. AppKit never owns either socket descriptor.
    let (control, worker_socket) = UnixStream::pair()?;
    control.set_read_timeout(Some(IO_DEADLINE))?;
    control.set_write_timeout(Some(IO_DEADLINE))?;
    let mut command = Command::new(worker.executable);
    command
        .arg(worker.flag)
        .env(
            "AITOOLS_NATIVE_TEXT_TRACE_ID",
            format!("native-wake-{}-{wake}", std::process::id()),
        )
        .stdin(Stdio::from(OwnedFd::from(worker_socket.try_clone()?)))
        .stdout(Stdio::from(OwnedFd::from(worker_socket)));
    let mut child = OwnedPanel(command.spawn()?);
    // Drop Command's configured copy of the child's endpoints before reading EOF.
    drop(command);
    let mut stream = BufReader::new(control);
    wire::write(stream.get_mut(), request)?;
    emit(
        output,
        &json!({"phase": "text-host", "host_pid": child.0.id()}),
    )?;
    let packaged = matches!(
        worker.flag,
        "--packaged-indexed-plugin" | "--user-indexed-plugin"
    );
    let mut expect_retirement = false;
    let mut revision = 0u64;
    loop {
        match wire::read(&mut stream)? {
            TextEvent::Rows {
                revision: next,
                titles,
            } if !expect_retirement => {
                ensure!(
                    revision.checked_add(1) == Some(next),
                    "unexpected native row revision"
                );
                revision = next;
                apply(owner, wake, TextEvent::Rows { revision, titles });
                let request = loop {
                    match editor_command(owner, wake) {
                        EditorCommand::Send(request) => break request,
                        EditorCommand::Closed => break ListCommand::Close {},
                        EditorCommand::Wait => changed
                            .recv_timeout(IDLE_DEADLINE)
                            .context("native list idle deadline")?,
                    }
                };
                expect_retirement = matches!(request, ListCommand::Close {});
                wire::write(stream.get_mut(), &request)?;
            }
            TextEvent::Window {}
                if !expect_retirement
                    && revision == 0
                    && (packaged || worker.flag == "--exercise-indexed-plugin") =>
            {
                expect_retirement = true;
                stream
                    .get_ref()
                    .set_read_timeout((!packaged).then_some(Duration::from_secs(65)))?;
                run_on_main(|mtm| {
                    let owner = owner.get(mtm);
                    if active_for(owner, wake) {
                        owner.hide();
                    }
                });
                emit(output, &json!({"phase": "text-window"}))?;
                if packaged {
                    await_preview_destruction(&mut stream, IO_DEADLINE)?;
                }
            }
            event @ TextEvent::Complete { .. } if !expect_retirement => {
                expect_retirement = true;
                apply(owner, wake, event);
            }
            TextEvent::Retired {} if expect_retirement => break,
            _ => bail!("unexpected native text reply"),
        }
    }
    ensure!(stream.fill_buf()?.is_empty(), "extra native text output");
    ensure!(
        reap_after_eof(&mut child.0)?.success(),
        "unclean text host exit"
    );
    Ok(())
}

fn editor_command(owner: &MainThreadBound<&Owner>, wake: u64) -> EditorCommand {
    run_on_main(|mtm| {
        let owner = owner.get(mtm);
        if !active_for(owner, wake) {
            return EditorCommand::Closed;
        }
        owner
            .native_text
            .get()
            .and_then(|view| view.command())
            .map_or(EditorCommand::Wait, EditorCommand::Send)
    })
}

fn apply(owner: &MainThreadBound<&Owner>, wake: u64, event: TextEvent) {
    run_on_main(move |mtm| {
        let owner = owner.get(mtm);
        if active_for(owner, wake) {
            if let (Some(view), Some(controls)) = (owner.native_text.get(), owner.controls.get()) {
                view.apply(event, controls);
            }
        }
    });
}

/// The socket has no deadline while the human is using the window. Once its
/// destruction is confirmed, the same socket is bounded again before retirement.
fn await_preview_destruction(
    stream: &mut BufReader<UnixStream>,
    retirement: Duration,
) -> anyhow::Result<()> {
    let event: TextEvent = wire::read(stream)?;
    anyhow::ensure!(
        matches!(event, TextEvent::Destroyed {}),
        "missing exact preview guest destruction"
    );
    stream.get_ref().set_read_timeout(Some(retirement))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spec_016_preview_owner_starts_retirement_only_on_destruction() -> anyhow::Result<()> {
        use crate::transient_list_protocol as wire;
        for (event, expected) in [
            (TextEvent::Retired {}, false),
            (TextEvent::Destroyed {}, true),
        ] {
            let (owner, mut worker) = UnixStream::pair()?;
            wire::write(&mut worker, &event)?;
            let mut stream = BufReader::new(owner);
            let deadline = Duration::from_secs(2);
            assert_eq!(
                await_preview_destruction(&mut stream, deadline).is_ok(),
                expected
            );
            assert_eq!(
                stream.get_ref().read_timeout()?,
                expected.then_some(deadline)
            );
        }
        Ok(())
    }
}
