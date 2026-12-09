//! SPEC-009-R3d: `mcp serve --transport` refuses anything but `stdio` at parse time.
//!
//! Every case runs the real `aitools` binary. The contract under test is the failure
//! surface of a rejected transport name, not the protocol behind it: exit code, stdout
//! silence, the words the message must contain, and what `--help` reveals before a user
//! guesses wrong. Accept/reject sets are pinned too, so a "clearer message" cannot
//! quietly become a different CLI.

use std::io::{BufRead, BufReader, Read, Write};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

/// How long a refusal may take before we call it a hang.
const ANSWER_TIMEOUT: Duration = Duration::from_secs(20);

/// Raw capture of one CLI invocation: exit code, stdout bytes, stderr bytes.
struct Run {
    code: Option<i32>,
    stdout: String,
    stderr: String,
}

impl Run {
    /// Fails with the captured streams quoted, so a red run is readable without a re-run.
    fn expect(&self, what: &str, haystack: &str) {
        assert!(haystack.contains(what), "expected {what:?} in {haystack:?}");
    }
}

/// Spawns `aitools mcp serve <args>` with piped stdio, optionally writes `stdin_bytes`
/// without closing the pipe, then reads both output streams with a wall-clock guard.
///
/// Keeping stdin open is the point: a refusal that starts the stdio loop would sit and
/// wait for input here instead of exiting, which is exactly the failure mode R3d removes.
fn serve(args: &[&str], stdin_bytes: &[u8]) -> Run {
    let mut child: Child = Command::new(env!("CARGO_BIN_EXE_aitools"))
        .arg("mcp")
        .arg("serve")
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn the aitools binary");

    if !stdin_bytes.is_empty() {
        child
            .stdin
            .as_mut()
            .expect("stdin is piped")
            .write_all(stdin_bytes)
            .expect("write stdin");
        // stdin stays open on purpose; the child must not need EOF to decide.
    } else {
        drop(child.stdin.take());
    }

    let mut out = Vec::new();
    let mut err = Vec::new();
    let mut stdout = BufReader::new(child.stdout.take().expect("stdout is piped"));
    let mut stderr = BufReader::new(child.stderr.take().expect("stderr is piped"));
    let join_out = thread::spawn(move || {
        let _ = stdout.read_to_end(&mut out);
        out
    });
    let join_err = thread::spawn(move || {
        let _ = stderr.read_to_end(&mut err);
        err
    });

    // Both pipes close when the refused child exits, so these reads terminate on their own.
    let code = wait_for_exit(&mut child);
    let out = join_out.join().unwrap_or_default();
    let err = join_err.join().unwrap_or_default();

    Run {
        code,
        stdout: String::from_utf8_lossy(&out).into_owned(),
        stderr: String::from_utf8_lossy(&err).into_owned(),
    }
}

/// Waits for the child to exit on its own; a still-running child is a hang, not a failure mode.
fn wait_for_exit(child: &mut Child) -> Option<i32> {
    let deadline = std::time::Instant::now() + ANSWER_TIMEOUT;
    loop {
        if let Some(status) = child.try_wait().expect("try_wait") {
            return status.code();
        }
        if std::time::Instant::now() >= deadline {
            let _ = child.kill();
            panic!(
                "`aitools mcp serve` did not exit within {}s",
                ANSWER_TIMEOUT.as_secs()
            );
        }
        thread::sleep(Duration::from_millis(20));
    }
}

/// A modern-era `server/discover` frame, the cheapest way to see whether a session started.
fn discover_frame() -> String {
    format!(
        concat!(
            "{{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"server/discover\",\"params\":",
            "{{\"_meta\":{{\"io.modelcontextprotocol/protocolVersion\":\"{}\",",
            "\"io.modelcontextprotocol/clientCapabilities\":{{}}}}}}}}\n"
        ),
        aitools_cli::SUPPORTED_PROTOCOL_VERSIONS[0]
    )
}

#[test]
fn spec_009_r3d_http_transport_refusal_names_the_value_option_and_supported_set() {
    let run = serve(&["--transport", "http"], b"");

    // A usage error is a usage error: same exit code as `--transport` with no value.
    assert_eq!(
        run.code,
        Some(2),
        "stderr was {:?}, stdout was {:?}",
        run.stderr,
        run.stdout
    );
    assert!(
        run.stdout.is_empty(),
        "stdout must stay empty: {:?}",
        run.stdout
    );

    // Three named things: the bad value, the option, the accepted set.
    for needle in ["'http'", "--transport", "stdio", "possible values"] {
        run.expect(needle, &run.stderr);
    }
    // The old form was `Error: "unsupported transport 'http'; use stdio"` — a Debug-quoted
    // string that reads like an internal fault. It must not come back.
    assert!(
        !run.stderr.contains("Error: \""),
        "refusal regressed into a Debug-quoted internal error: {:?}",
        run.stderr
    );
    assert!(
        run.stderr.to_lowercase().contains("error:"),
        "clap should report this as an error line: {:?}",
        run.stderr
    );
}

#[test]
fn spec_009_r3d_refusal_writes_no_frames_and_starts_no_session() {
    // Feed a valid modern frame after asking for an unavailable transport. If the refusal
    // happened after the loop started, stdout would carry a discover answer (or nothing at
    // all until the client hangs); neither is acceptable.
    let stdin = discover_frame();
    let run = serve(&["--transport", "http"], stdin.as_bytes());

    assert_eq!(run.code, Some(2), "stderr was {:?}", run.stderr);
    assert!(
        run.stdout.is_empty(),
        "a refused transport wrote protocol frames: {:?}",
        run.stdout
    );
    assert!(
        !run.stdout.contains("jsonrpc"),
        "stdout is not protocol-silent: {:?}",
        run.stdout
    );
    run.expect("http", &run.stderr);
}

#[test]
fn spec_009_r3d_every_non_stdio_name_is_refused() {
    // Transport names are matched exactly; case differences are not aliases.
    for value in ["HTTP", "sse", "streamable-http", "stdio ", ""] {
        let run = serve(&["--transport", value], b"");
        assert_eq!(
            run.code,
            Some(2),
            "value {value:?} exited {:?} with stderr {:?}",
            run.code,
            run.stderr
        );
        assert!(run.stdout.is_empty(), "value {value:?} wrote to stdout");
        for needle in ["--transport", "stdio"] {
            assert!(
                run.stderr.contains(needle),
                "value {value:?} message lacks {needle:?}: {:?}",
                run.stderr
            );
        }
        assert!(
            !run.stderr.contains("Error: \""),
            "value {value:?} produced a Debug-quoted error: {:?}",
            run.stderr
        );
    }
}

#[test]
fn spec_009_r3d_help_documents_the_only_supported_transport() {
    // Learn the boundary before triggering it: the option's own help line must carry the
    // accepted value and the statement that HTTP is not built in this release.
    let run = serve(&["--help"], b"");
    assert_eq!(run.code, Some(0), "stderr was {:?}", run.stderr);
    for needle in ["--transport", "stdio", "possible values"] {
        run.expect(needle, &run.stdout);
    }
    assert!(
        run.stdout.to_lowercase().contains("http"),
        "help never mentions http, so a reader cannot learn it is absent: {:?}",
        run.stdout
    );

    // `mcp --help` must not present `serve` as an undocumented command.
    let parent = Command::new(env!("CARGO_BIN_EXE_aitools"))
        .args(["mcp", "--help"])
        .output()
        .expect("run aitools mcp --help");
    let text = String::from_utf8_lossy(&parent.stdout).into_owned();
    assert!(
        parent.status.code() == Some(0),
        "mcp --help exited non-zero"
    );
    assert!(text.contains("serve"), "no serve row in {:?}", text);
    let serve_row = text
        .lines()
        .find(|l| l.trim_start().starts_with("serve"))
        .expect("serve line present");
    assert!(
        !serve_row.trim_end().ends_with("serve"),
        "`mcp --help` still lists serve with no description: {:?}",
        serve_row
    );
}

#[test]
fn spec_009_r3d_stdio_still_serves_a_discover_frame() {
    // The accept half must not move: `--transport stdio` still answers one lockstep frame.
    let stdin = discover_frame();
    let mut child = Command::new(env!("CARGO_BIN_EXE_aitools"))
        .args(["mcp", "serve", "--transport", "stdio"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn stdio server");
    child
        .stdin
        .as_mut()
        .expect("stdin")
        .write_all(stdin.as_bytes())
        .expect("write discover frame");

    let (tx, rx) = mpsc::channel();
    let mut stdout = BufReader::new(child.stdout.take().expect("stdout"));
    thread::spawn(move || {
        let mut line = String::new();
        let read = stdout.read_line(&mut line);
        let _ = tx.send((read, line));
    });
    let (read, line) = rx
        .recv_timeout(ANSWER_TIMEOUT)
        .expect("answer to the discover frame arrives without closing stdin");
    assert!(read.unwrap_or(0) > 0, "no bytes came back");

    let value: serde_json::Value = serde_json::from_str(line.trim())
        .unwrap_or_else(|e| panic!("first stdout line is not JSON ({e}): {line:?}"));
    assert_eq!(value["id"], serde_json::json!(1));
    let versions = value["result"]["supportedVersions"]
        .as_array()
        .unwrap_or_else(|| panic!("discover result lost its version list: {value}"));
    assert_eq!(
        versions.len(),
        aitools_cli::SUPPORTED_PROTOCOL_VERSIONS.len()
    );
    assert_eq!(
        versions[0].as_str(),
        Some(aitools_cli::SUPPORTED_PROTOCOL_VERSIONS[0])
    );

    drop(child.stdin.take());
    let status = wait_for_exit(&mut child);
    assert_eq!(status, Some(0), "stdio session exited {:?}", status);
}

#[test]
fn spec_009_r3d_omitted_flag_defaults_to_stdio() {
    // Dropping the flag must not turn it into a required argument.
    let stdin = discover_frame();
    let mut child = Command::new(env!("CARGO_BIN_EXE_aitools"))
        .args(["mcp", "serve"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn bare serve");
    child
        .stdin
        .as_mut()
        .expect("stdin")
        .write_all(stdin.as_bytes())
        .expect("write discover frame");

    let (tx, rx) = mpsc::channel();
    let mut stdout = BufReader::new(child.stdout.take().expect("stdout"));
    thread::spawn(move || {
        let mut line = String::new();
        let read = stdout.read_line(&mut line);
        let _ = tx.send((read, line));
    });
    let (read, line) = rx
        .recv_timeout(ANSWER_TIMEOUT)
        .expect("`mcp serve` with no --transport still answers on stdio");
    assert!(read.unwrap_or(0) > 0, "no bytes came back");
    assert!(
        line.contains("supportedVersions"),
        "bare serve answered something else: {line:?}"
    );

    drop(child.stdin.take());
    assert_eq!(wait_for_exit(&mut child), Some(0));
}
