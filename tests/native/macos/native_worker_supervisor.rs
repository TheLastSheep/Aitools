//! Pipe supervisor for the hidden native process rotation control.

use std::ffi::OsString;
use std::io::{self, Read, Write};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::time::Instant;

#[cfg(persistent_shortcut)]
mod resident_hotkey_probe;

#[cfg(persistent_shortcut)]
const WORKER_MODE: &str = "--externally-registered-worker";
#[cfg(not(persistent_shortcut))]
const WORKER_MODE: &str = "--ime-rotation-worker";

struct Worker {
    child: Child,
    input: Option<ChildStdin>,
    output: ChildStdout,
}

impl Worker {
    fn start(args: &[OsString]) -> io::Result<Self> {
        let mut child = Command::new(&args[0])
            .arg(WORKER_MODE)
            .args(&args[1..])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()?;
        // Stdio::piped above guarantees both handles on successful spawn.
        let input = child.stdin.take().expect("missing worker input");
        let output = child.stdout.take().expect("missing worker output");
        let mut worker = Self {
            child,
            input: Some(input),
            output,
        };
        worker.expect(b'r')?;
        Ok(worker)
    }

    fn expect(&mut self, expected: u8) -> io::Result<()> {
        let mut byte = [0];
        self.output.read_exact(&mut byte)?;
        if byte[0] != expected {
            return Err(io::Error::other("unexpected worker acknowledgement"));
        }
        Ok(())
    }

    fn send(&mut self, command: u8) -> io::Result<()> {
        self.input
            .as_mut()
            .ok_or_else(|| io::Error::other("worker input closed"))?
            .write_all(&[command])?;
        self.expect(command)
    }

    fn retire(mut self) -> io::Result<()> {
        drop(self.input.take());
        if !self.child.wait()?.success() {
            return Err(io::Error::other("native worker did not exit cleanly"));
        }
        Ok(())
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        if matches!(self.child.try_wait(), Ok(None)) {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}

fn observe(out: &mut impl Write, phase: &str, worker: &Worker, started: Instant) -> io::Result<()> {
    writeln!(
        out,
        "{phase} {} {}",
        worker.child.id(),
        started.elapsed().as_micros()
    )?;
    out.flush()
}

#[cfg(not(persistent_shortcut))]
fn main() -> io::Result<()> {
    serve()
}

#[cfg(persistent_shortcut)]
extern "C" fn ignore_fixture_press(
    _: *mut std::ffi::c_void,
    _: *mut std::ffi::c_void,
    _: *mut std::ffi::c_void,
) -> i32 {
    0
}

#[cfg(persistent_shortcut)]
fn main() -> io::Result<()> {
    // kVK_F17, controlKey | shiftKey; never route keys or work in the callback.
    resident_hotkey_probe::run_registered(0x40, (1 << 12) | (1 << 9), ignore_fixture_press, || {
        std::thread::Builder::new()
            .name("worker-supervisor".into())
            .spawn(|| {
                // serve() owns and reaps the worker before we exit the Carbon probe.
                std::process::exit(match serve() {
                    Ok(()) => 0,
                    Err(error) => {
                        eprintln!("{error}");
                        1
                    }
                });
            })?;
        Ok(())
    })
}

fn serve() -> io::Result<()> {
    let mut args = std::env::args_os().skip(1);
    let rotate = match args.next().as_deref().and_then(|mode| mode.to_str()) {
        Some("rotate") if !cfg!(persistent_shortcut) => true,
        Some("persistent") if cfg!(persistent_shortcut) => true,
        Some("reuse") if !cfg!(persistent_shortcut) => false,
        _ => return Err(io::Error::other("unexpected comparison mode")),
    };
    let args: Vec<_> = args.collect();
    if args.len() < 2 {
        return Err(io::Error::other("expected worker binary and plugin roots"));
    }
    let mut out = io::stdout().lock();
    let started = Instant::now();
    let mut worker = Worker::start(&args)?;
    observe(&mut out, "ready", &worker, started)?;
    let mut active = false;
    let mut command = [0];
    let mut stdin = io::stdin().lock();
    while stdin.read(&mut command)? != 0 {
        let started = Instant::now();
        match command[0] {
            b'u' if !active => {
                worker.send(b'u')?;
                active = true;
                observe(&mut out, "used", &worker, started)?;
            }
            b'd' if active => {
                worker.send(b'd')?;
                if rotate {
                    worker.retire()?;
                    worker = Worker::start(&args)?;
                }
                active = false;
                observe(&mut out, "idle", &worker, started)?;
            }
            b'q' => return worker.retire(),
            _ => return Err(io::Error::other("invalid supervisor command")),
        }
    }
    worker.retire()
}
