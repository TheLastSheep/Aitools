//! The native fixture's owned child, ordinary retirement, and signal-exit recovery.

use std::{
    io::{BufRead, BufReader, Write},
    os::unix::process::ExitStatusExt,
    path::Path,
    process::{Child, Command, ExitStatus, Stdio},
    thread,
    time::{Duration, Instant},
};

use anyhow::{bail, ensure, Context};
use serde_json::json;

use crate::{
    indexed_panel::OwnedPanel,
    transient_html_protocol::HtmlEvent,
    transient_list_protocol::{self as wire, Request},
    transient_list_resident::{emit, expect},
};

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Retirement {
    Normal,
    Signaled(i32),
}

pub(super) fn run(
    executable: &Path,
    indexed: bool,
    request: &Request,
    entries: usize,
    input: &mut impl BufRead,
    output: &mut impl Write,
) -> anyhow::Result<Retirement> {
    let mut child = OwnedPanel(
        Command::new(executable)
            .arg(if indexed {
                "--exercise-indexed-html"
            } else {
                "--exercise-visible-html"
            })
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()?,
    );
    let mut tx = child.0.stdin.take().context("missing HTML request pipe")?;
    let mut rx = BufReader::new(child.0.stdout.take().context("missing HTML result pipe")?);
    wire::write(&mut tx, request)?;
    let (first_us, reuse_us, host_entries) = match wire::read(&mut rx)? {
        HtmlEvent::Opened {
            first_us,
            reuse_us,
            entries,
        } if !indexed => (first_us, Some(reuse_us), entries),
        HtmlEvent::IndexedOpened { first_us, entries } if indexed => (first_us, None, entries),
        _ => bail!("wanted visible guest action verification"),
    };
    ensure!(
        host_entries == entries,
        "native and host index counts differ"
    );
    emit(
        output,
        &json!({"phase": "active", "host_pid": child.0.id(), "first_us": first_us, "reuse_us": reuse_us}),
    )?;
    if !indexed {
        expect(input, b"close\n")?;
        wire::write(&mut tx, &Request::Shutdown {})?;
    }
    drop(tx);
    let acknowledged = !rx.fill_buf()?.is_empty();
    if acknowledged {
        ensure!(
            matches!(wire::read(&mut rx)?, HtmlEvent::Retired {}),
            "unexpected HTML retirement frame"
        );
        ensure!(
            rx.fill_buf()?.is_empty(),
            "unrequested output after HTML retirement"
        );
    }
    let status = reap_after_eof(&mut child.0)?;
    classify_exit(indexed, acknowledged, status)
}

pub(super) fn reap_after_eof(child: &mut Child) -> anyhow::Result<ExitStatus> {
    // EOF may arrive before the child is waitable. A live child that closed
    // its output cannot indefinitely hold up the fixture's worker.
    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        if let Some(status) = child.try_wait()? {
            return Ok(status);
        }
        ensure!(
            Instant::now() < deadline,
            "companion stayed alive after event EOF"
        );
        thread::sleep(Duration::from_millis(10));
    }
}

fn classify_exit(
    indexed: bool,
    acknowledged: bool,
    status: ExitStatus,
) -> anyhow::Result<Retirement> {
    match (indexed, acknowledged, status.success(), status.signal()) {
        (_, true, true, _) => Ok(Retirement::Normal),
        (true, false, false, Some(signal)) => Ok(Retirement::Signaled(signal)),
        _ => bail!(
            "HTML host exit ({status}) did not match retirement acknowledgement ({acknowledged})"
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::{classify_exit, ExitStatus, ExitStatusExt, Retirement};

    #[test]
    fn spec_016_html_signal_recovery_requires_missing_ack_and_signal() -> anyhow::Result<()> {
        let signal = ExitStatus::from_raw(9);
        let success = ExitStatus::from_raw(0);
        let failure = ExitStatus::from_raw(1 << 8);
        assert_eq!(classify_exit(true, false, signal)?, Retirement::Signaled(9));
        assert_eq!(classify_exit(true, true, success)?, Retirement::Normal);
        for (indexed, acknowledged, status) in [
            (false, false, signal),
            (true, true, signal),
            (true, false, success),
            (true, false, failure),
            (true, true, failure),
        ] {
            assert!(classify_exit(indexed, acknowledged, status).is_err());
        }
        Ok(())
    }
}
