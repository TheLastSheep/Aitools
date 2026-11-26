//! Private prewarm/commit handshake for the unbundled native owner control.

use std::io::{ErrorKind, Read, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use anyhow::{bail, ensure, Context};

const TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Clone, Copy)]
pub enum TransferStage {
    Prewarmed,
    Released,
    Claimed,
}

#[derive(Default)]
pub struct Transfer<'a> {
    pub claim_first: bool,
    pub observe: Option<&'a dyn Fn(TransferStage) -> anyhow::Result<()>>,
}

impl Transfer<'_> {
    fn observe(&self, stage: TransferStage) -> anyhow::Result<()> {
        match self.observe {
            Some(probe) => probe(stage),
            None => Ok(()),
        }
    }
}

pub struct Timing {
    pub warm_us: u64,
    pub transfer_us: u64,
}

// Before commit, this process owns the child and always reaps it on failure.
struct Uncommitted(Option<Child>);

impl Drop for Uncommitted {
    fn drop(&mut self) {
        if let Some(child) = self.0.as_mut() {
            if matches!(child.try_wait(), Ok(None)) {
                let _ = child.kill();
                let _ = child.wait();
            }
        }
    }
}

pub fn replace(
    successor_mode: &str,
    roots: &[PathBuf],
    generation: u32,
    fail_on_acquire: bool,
    release: impl FnOnce() -> anyhow::Result<()>,
    reclaim: impl FnOnce() -> anyhow::Result<()>,
    transfer: Transfer<'_>,
) -> anyhow::Result<bool> {
    let mut released = false;
    let mut child = Uncommitted(None);
    // An observer error must not implicitly send EOF while restoring ownership.
    let mut commit_stream = None;
    let result = (|| {
        let dir = tempfile::Builder::new()
            .prefix("aitools-owner-")
            .tempdir_in("/tmp")?;
        let socket = dir.path().join("handoff.sock");
        let listener = UnixListener::bind(&socket)?;
        listener.set_nonblocking(true)?;
        let start = Instant::now();
        child.0 = Some(
            Command::new(std::env::current_exe()?)
                .arg(successor_mode)
                .arg(&socket)
                .arg(
                    generation
                        .checked_add(1)
                        .context("generation overflow")?
                        .to_string(),
                )
                .arg(if fail_on_acquire { "fail" } else { "ok" })
                .args(roots)
                .stdin(Stdio::inherit())
                .stdout(Stdio::inherit())
                .spawn()?,
        );
        let accepted = loop {
            match listener.accept() {
                Ok((peer, _)) => break peer,
                Err(err) if err.kind() == ErrorKind::WouldBlock && start.elapsed() < TIMEOUT => {
                    let status = child.0.as_mut().context("successor missing")?.try_wait()?;
                    ensure!(status.is_none(), "successor exited before readiness");
                    std::thread::sleep(Duration::from_millis(2));
                }
                Err(err) => return Err(err).context("no ready successor"),
            }
        };
        let peer = commit_stream.insert(accepted);
        // macOS can propagate the listener's nonblocking flag to an accepted socket.
        peer.set_nonblocking(false)?;
        set_timeouts(peer)?;
        expect(peer, b'r').context("successor did not confirm readiness")?;
        let warm_us = micros(start)?;
        transfer.observe(TransferStage::Prewarmed)?;
        let started = Instant::now();
        let release = || {
            release()?;
            released = true;
            transfer.observe(TransferStage::Released)
        };
        let mut claim = || {
            peer.write_all(b"g")?;
            expect(peer, b'g')?;
            transfer.observe(TransferStage::Claimed)
        };
        if transfer.claim_first {
            // Non-exclusive Carbon registrations can overlap. If the incumbent
            // opened, release will veto and the uncommitted child gets reaped.
            claim()?;
            release()?;
        } else {
            release()?;
            claim()?;
        }
        let transfer_us = micros(started)?;
        let mut commit = [b'c'; 17];
        commit[1..9].copy_from_slice(&warm_us.to_le_bytes());
        commit[9..].copy_from_slice(&transfer_us.to_le_bytes());
        peer.write_all(&commit)?;
        // The successor now owns registration and the inherited driver handles.
        drop(child.0.take());
        Ok::<_, anyhow::Error>(())
    })();
    match result {
        Ok(()) => Ok(true),
        Err(err) => {
            // With non-exclusive overlap, restore the incumbent before reaping
            // a still-live, uncommitted successor. The other controls retain
            // their original registration ordering, including during rollback.
            if released && transfer.claim_first {
                reclaim().context("could not restore incumbent shortcut ownership")?;
                drop(child);
            } else {
                drop(child);
                if released {
                    reclaim().context("could not restore incumbent shortcut ownership")?;
                }
            }
            eprintln!("pre-commit successor failed: {err}");
            Ok(false)
        }
    }
}

pub fn await_commit(
    path: &Path,
    fail_on_acquire: bool,
    claim: impl FnOnce() -> anyhow::Result<()>,
) -> anyhow::Result<Timing> {
    let mut peer = UnixStream::connect(path)?;
    set_timeouts(&peer)?;
    peer.write_all(b"r")?;
    expect(&mut peer, b'g')?;
    if fail_on_acquire {
        bail!("fixture requested successor failure before acquire");
    }
    claim()?;
    peer.write_all(b"g")?;
    expect(&mut peer, b'c')?;
    let mut warm = [0; 8];
    let mut transfer = [0; 8];
    peer.read_exact(&mut warm)?;
    peer.read_exact(&mut transfer)?;
    Ok(Timing {
        warm_us: u64::from_le_bytes(warm),
        transfer_us: u64::from_le_bytes(transfer),
    })
}

fn micros(start: Instant) -> anyhow::Result<u64> {
    u64::try_from(start.elapsed().as_micros()).context("timing overflow")
}

fn expect(peer: &mut UnixStream, expected: u8) -> anyhow::Result<()> {
    let mut byte = [0];
    peer.read_exact(&mut byte)?;
    ensure!(byte[0] == expected, "unexpected handoff state");
    Ok(())
}

fn set_timeouts(peer: &UnixStream) -> std::io::Result<()> {
    peer.set_read_timeout(Some(TIMEOUT))?;
    peer.set_write_timeout(Some(TIMEOUT))
}
