//! SPEC-009-R3c — external-Agent acceptance, executable.
//!
//! These tests are the machine half of
//! [`docs/verification/mcp-external-agent-acceptance.md`](../../../../docs/verification/mcp-external-agent-acceptance.md).
//! Unlike `tests/mcp_protocol.rs`, which may batch every frame in one write and read the transcript
//! afterwards, each client here behaves like a real MCP host: it writes exactly one request, waits
//! for that answer, and only then writes the next one. A server that buffers instead of flushing per
//! frame passes a batched transcript and deadlocks a real client, so the ordering is the assertion.
//!
//! Nothing in this file contacts a third-party client, the network, the desktop host, or a user
//! profile. Items that need a real Claude Code / Codex / Gemini CLI / Cursor session stay BLOCKED in
//! the checklist and are deliberately not simulated here.

use std::io::{BufRead, BufReader, LineWriter, Read, Write};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use aitools_cli::{MAX_FRAME_BYTES, MAX_INPUT_BYTES, SUPPORTED_PROTOCOL_VERSIONS};
use serde_json::{json, Value};

const VERSION_KEY: &str = "io.modelcontextprotocol/protocolVersion";
const CAPABILITIES_KEY: &str = "io.modelcontextprotocol/clientCapabilities";
const SERVER_INFO_KEY: &str = "io.modelcontextprotocol/serverInfo";

/// How long a single lockstep answer may take before the session counts as deadlocked. The bound is
/// generous (the same binary answers a batched transcript in well under a second) so that only a
/// missing per-frame flush can trip it.
const ANSWER_TIMEOUT: Duration = Duration::from_secs(10);

struct McpClient {
    label: &'static str,
    child: Child,
    stdin: LineWriter<ChildStdin>,
    answers: Receiver<String>,
    stderr: Arc<Mutex<Vec<u8>>>,
    seq: i64,
}

impl McpClient {
    fn spawn(label: &'static str) -> Self {
        let mut child = Command::new(env!("CARGO_BIN_EXE_aitools"))
            .args(["mcp", "serve"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("the CLI binary starts");
        let stdin = child.stdin.take().expect("piped stdin");
        let stdout = child.stdout.take().expect("piped stdout");
        let mut stderr = child.stderr.take().expect("piped stderr");

        let (tx, answers) = channel::<String>();
        thread::spawn(move || {
            let mut reader = BufReader::new(stdout);
            let mut line = String::new();
            loop {
                line.clear();
                match reader.read_line(&mut line) {
                    Ok(0) => break,
                    Ok(_) => {
                        let trimmed = line.trim_end_matches(['\n', '\r']);
                        if tx.send(trimmed.to_string()).is_err() {
                            break;
                        }
                    }
                    Err(_) => break,
                }
            }
        });
        let sink = Arc::new(Mutex::new(Vec::new()));
        let err_sink = Arc::clone(&sink);
        thread::spawn(move || {
            let mut buffer = Vec::new();
            stderr.read_to_end(&mut buffer).expect("stderr drains");
            *err_sink.lock().expect("stderr lock") = buffer;
        });

        Self {
            label,
            child,
            stdin: LineWriter::new(stdin),
            answers,
            stderr: sink,
            seq: 0,
        }
    }

    fn next_id(&mut self) -> i64 {
        self.seq += 1;
        self.seq
    }

    /// Write one line and return immediately; used for notifications, which must not be answered.
    fn send_raw(&mut self, line: &str) {
        writeln!(self.stdin, "{line}").expect("the client can write a frame to the server");
        self.stdin.flush().expect("the client flushes its request");
    }

    /// One request, then block for exactly one answer. This is the property the batched tests cannot
    /// show: the server must answer before the client is willing to send again.
    fn ask(&mut self, frame: &Value) -> Value {
        let label = self.label;
        let id = frame.get("id").cloned().unwrap_or(json!(null));
        self.send_raw(&frame.to_string());
        let line = match self.answers.recv_timeout(ANSWER_TIMEOUT) {
            Ok(line) => line,
            Err(RecvTimeoutError::Timeout) => panic!(
                "[{label}] request {id} got no answer within {}s while the client has not written again — a real MCP host deadlocks here",
                ANSWER_TIMEOUT.as_secs()
            ),
            Err(RecvTimeoutError::Disconnected) => {
                panic!("[{label}] the server closed stdout before answering {id}")
            }
        };
        let frame: Value = serde_json::from_str(&line).unwrap_or_else(|error| {
            panic!("[{}] stdout carried non-JSON {line:?}: {error}", self.label)
        });
        assert_eq!(frame["jsonrpc"], "2.0", "[{label}] {frame}");
        assert_eq!(
            frame["id"], id,
            "[{label}] answered the wrong request: {frame}"
        );
        assert!(
            frame.get("result").is_some() ^ frame.get("error").is_some(),
            "[{label}] every answer carries exactly one of result/error: {frame}"
        );
        frame
    }

    /// The id handed to the most recent request; used to prove a shared transcript stays separate.
    fn last_id(&self) -> i64 {
        self.seq
    }

    fn modern(&mut self, method: &str, version: &str, extra: Option<Value>) -> Value {
        let id = self.next_id();
        let mut params = extra.unwrap_or_else(|| json!({}));
        params["_meta"] = json!({ VERSION_KEY: version, CAPABILITIES_KEY: {} });
        self.ask(&json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}))
    }

    fn legacy(&mut self, method: &str, params: Value) -> Value {
        let id = self.next_id();
        self.ask(&json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}))
    }

    /// A notification must produce nothing. Wait out a short silence rather than trusting order.
    fn expect_silence(&mut self, about: &str) {
        let label = self.label;
        match self.answers.recv_timeout(Duration::from_millis(750)) {
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => {
                panic!(
                    "[{}] stdout closed while checking silence after {about}",
                    self.label
                )
            }
            Ok(line) => panic!("[{label}] answered a notification ({about}) with {line}"),
        }
    }

    /// Close stdin, require a clean exit, and hand back the answered frames plus stderr.
    fn finish(mut self) -> String {
        let label = self.label;
        drop(self.stdin);
        let deadline = Instant::now() + Duration::from_secs(20);
        let exit = loop {
            let status = self.child.try_wait().expect("try_wait works");
            if let Some(status) = status {
                break status;
            }
            if Instant::now() > deadline {
                let _ = self.child.kill();
                panic!("[{label}] still running 20s after stdin closed");
            }
            thread::sleep(Duration::from_millis(20));
        };
        let mut drained = vec![];
        while let Ok(line) = self.answers.recv_timeout(Duration::from_millis(250)) {
            drained.push(line);
        }
        let stderr = String::from_utf8_lossy(&self.stderr.lock().expect("stderr lock")).to_string();
        assert!(
            exit.success(),
            "[{label}] clean EOF must exit 0, got {exit:?}; stderr: {stderr}"
        );
        assert!(
            drained.is_empty(),
            "[{label}] the server answered {} frame(s) after the client's last request: {drained:?}",
            drained.len()
        );
        for line in stderr.lines() {
            let trimmed = line.trim();
            let looks_like_frame = trimmed.starts_with('{')
                && serde_json::from_str::<Value>(trimmed)
                    .is_ok_and(|value| value["jsonrpc"].is_string());
            assert!(
                !looks_like_frame,
                "[{label}] protocol frames belong on stdout only, stderr carried {trimmed:?}"
            );
        }
        stderr
    }
}

fn code(frame: &Value) -> Option<i64> {
    frame.get("error")?.get("code")?.as_i64()
}

fn tool_names(list_result: &Value) -> Vec<String> {
    list_result["result"]["tools"]
        .as_array()
        .expect("tools is an array")
        .iter()
        .map(|tool| tool["name"].as_str().expect("named tool").to_string())
        .collect()
}

/// Every modern answer identifies the server; a legacy answer must not fake that envelope field.
fn assert_server_info(frame: &Value, label: &str) {
    let info = &frame["result"]["_meta"][SERVER_INFO_KEY];
    assert_eq!(info["name"], "aitools", "{label}: {frame}");
    assert!(
        info["version"].is_string(),
        "{label}: serverInfo.version must be a string: {frame}"
    );
}

#[test]
fn spec_009_r3c_modern_client_lockstep_session() {
    let mut client = McpClient::spawn("modern");

    let discover = client.modern("server/discover", "2026-07-28", None);
    assert_eq!(discover["result"]["resultType"], "complete");
    assert_eq!(
        discover["result"]["supportedVersions"],
        json!(SUPPORTED_PROTOCOL_VERSIONS),
        "advertised versions must be newest first and match the shipped contract"
    );
    assert_eq!(discover["result"]["cacheScope"], "public");
    let ttl = discover["result"]["ttlMs"]
        .as_u64()
        .expect("ttlMs is numeric");
    assert!(
        (1_000..=86_400_000).contains(&ttl),
        "ttlMs is a client cache hint and must be a sane positive span, got {ttl}"
    );
    assert!(
        discover["result"]["capabilities"].get("tools").is_some(),
        "a client decides whether to call tools/list based on this: {discover}"
    );
    assert_server_info(&discover, "discover");

    let list = client.modern("tools/list", "2026-07-28", None);
    let names = tool_names(&list);
    assert_eq!(
        names,
        vec![
            "text.base64_decode".to_string(),
            "text.base64_encode".to_string(),
            "text.json_format".to_string()
        ],
        "the advertised catalog is the executable one, in a stable order"
    );
    for tool in list["result"]["tools"].as_array().unwrap() {
        assert_eq!(tool["inputSchema"]["type"], "object", "{tool}");
        assert!(
            tool["description"]
                .as_str()
                .is_some_and(|text| !text.is_empty()),
            "external agents select tools on description text: {tool}"
        );
    }
    assert_server_info(&list, "tools/list");

    let call = client.modern(
        "tools/call",
        "2026-07-28",
        Some(json!({"name": "text.base64_encode", "arguments": {"input": "你好"}})),
    );
    assert_eq!(call["result"]["isError"], false);
    assert_eq!(call["result"]["structuredContent"]["output"], "5L2g5aW9");
    assert_eq!(
        call["result"]["content"][0]["text"],
        r#"{"output":"5L2g5aW9"}"#
    );
    assert_server_info(&call, "tools/call");

    client.send_raw(
        &json!({"jsonrpc": "2.0", "method": "notifications/cancelled",
                "params": {"requestId": "1", "reason": "the client changed its mind"}})
        .to_string(),
    );
    client.expect_silence("notifications/cancelled");

    let ping = client.modern("ping", "2026-07-28", None);
    assert_eq!(
        ping["result"].as_object().map(|result| result.len()),
        Some(1),
        "ping adds serverInfo to an otherwise empty result, nothing invented: {ping}"
    );
    assert_server_info(&ping, "ping");
    let stderr = client.finish();
    assert!(
        stderr.is_empty(),
        "a healthy session writes nothing to stderr, got {stderr:?}"
    );
}

#[test]
fn spec_009_r3c_legacy_client_handshake_session() {
    let mut client = McpClient::spawn("legacy");

    let handshake = client.legacy(
        "initialize",
        json!({"protocolVersion": "2025-11-25", "capabilities": {},
               "clientInfo": {"name": "claude-code", "version": "stub"}}),
    );
    assert_eq!(handshake["result"]["protocolVersion"], "2025-11-25");
    assert_eq!(handshake["result"]["serverInfo"]["name"], "aitools");
    assert!(
        handshake["result"].get("_meta").is_none(),
        "the legacy envelope must not carry the modern _meta field: {handshake}"
    );

    client.send_raw(
        &json!({"jsonrpc": "2.0", "method": "notifications/initialized", "params": {}}).to_string(),
    );
    client.expect_silence("notifications/initialized");

    let list = client.legacy("tools/list", json!({}));
    // Era parity: the same three tools a modern client sees, or the catalog differs by client.
    assert_eq!(
        tool_names(&list),
        vec![
            "text.base64_decode".to_string(),
            "text.base64_encode".to_string(),
            "text.json_format".to_string()
        ]
    );
    assert!(list["result"].get("_meta").is_none(), "{list}");

    let call = client.legacy(
        "tools/call",
        json!({"name": "text.base64_decode", "arguments": {"input": "5L2g5aW9"}}),
    );
    assert_eq!(call["result"]["structuredContent"]["output"], "你好");
    assert_eq!(call["result"]["isError"], false);

    // A legacy client that asks for the handshake version it does not implement still gets the
    // newest version this path supports, not the requested one.
    let newer = client.legacy(
        "initialize",
        json!({"protocolVersion": "2026-07-28", "capabilities": {},
               "clientInfo": {"name": "claude-code", "version": "stub"}}),
    );
    assert_eq!(newer["result"]["protocolVersion"], "2025-11-25", "{newer}");

    let ping = client.legacy("ping", json!({}));
    assert_eq!(ping["result"], json!({}));
    client.finish();
}

#[test]
fn spec_009_r3c_version_probe_recovery_sequence() {
    let mut client = McpClient::spawn("probe");

    // Step 1: a client configured for a version that does not exist yet must be told the list, not
    // silently downgraded.
    let refused = client.modern("server/discover", "2099-01-01", None);
    assert_eq!(code(&refused), Some(-32022), "{refused}");
    assert_eq!(refused["error"]["data"]["requested"], "2099-01-01");
    assert_eq!(
        refused["error"]["data"]["supported"],
        json!(SUPPORTED_PROTOCOL_VERSIONS)
    );

    // Step 2: recover by re-probing with a supported version.
    let discover = client.modern("server/discover", "2026-07-28", None);
    assert_eq!(discover["result"]["resultType"], "complete");

    // Step 3: `initialize` is gone from the modern path, and the error says what to call instead.
    let handshake = client.modern("initialize", "2026-07-28", Some(json!({})));
    assert_eq!(code(&handshake), Some(-32601), "{handshake}");
    assert_eq!(handshake["error"]["data"]["reason"], "handshake_removed");
    assert!(
        handshake["error"]["message"]
            .as_str()
            .unwrap_or_default()
            .contains("server/discover"),
        "the refusal must name the replacement: {handshake}"
    );

    // Step 4: the documented client requirement. A discovery probe with no version metadata is a
    // legacy request, so the method really is unknown — the checklist tells a client to put the
    // version in _meta on its very first request instead of assuming the probe is metadata-free.
    let bare = client.legacy("server/discover", json!({}));
    assert_eq!(code(&bare), Some(-32601), "{bare}");
    assert_eq!(bare["error"]["data"]["reason"], "unknown_method");

    // Step 5: an unrelated _meta (progress token only) must not trigger a version error either; it
    // keeps the request on the legacy path, where discover is not part of the contract.
    let progress_only = client.legacy(
        "server/discover",
        json!({"_meta": {"progressToken": "tok-1"}}),
    );
    assert_eq!(code(&progress_only), Some(-32601), "{progress_only}");

    // Step 6: a modern request missing the capability field is a parameter problem, named as such.
    let id = client.next_id();
    let partial = client.ask(&json!({
        "jsonrpc": "2.0", "id": id, "method": "tools/list",
        "params": {"_meta": {VERSION_KEY: "2026-07-28"}}
    }));
    assert_eq!(code(&partial), Some(-32602), "{partial}");
    assert_eq!(partial["error"]["data"]["reason"], CAPABILITIES_KEY);

    let ping = client.modern("ping", "2026-07-28", None);
    assert!(ping.get("result").is_some(), "{ping}");
    client.finish();
}

#[test]
fn spec_009_r3c_budget_and_failure_semantics() {
    let mut client = McpClient::spawn("budget");
    client.modern("server/discover", "2026-07-28", None);

    // Input over the 64 KiB text budget is a tool-level failure with a structured code, not a
    // transport error and not a truncation that reports success.
    let oversized_input = "啊".repeat(MAX_INPUT_BYTES);
    assert!(oversized_input.len() > MAX_INPUT_BYTES);
    let refused = client.modern(
        "tools/call",
        "2026-07-28",
        Some(json!({"name": "text.base64_encode", "arguments": {"input": oversized_input}})),
    );
    assert_eq!(refused["result"]["isError"], true, "{refused}");
    assert_eq!(
        refused["result"]["structuredContent"]["errorCode"],
        "input_too_large"
    );
    assert!(
        code(&refused).is_none(),
        "budget refusals are results, not JSON-RPC errors"
    );

    // A name outside the catalog is a malformed request, and MCP says so with a protocol error
    // (-32602), not a result that reports failure. This was written as `isError: true` first, which
    // is the wrong expectation: `unsupported_capability` belongs to a *registered* tool with no
    // local executor, and the shipped catalog advertises only the three backed tools, so a real
    // client cannot reach it. That guard stays source-only (spec_009_r3a_unimplemented_tools_never_report_success).
    let unknown = client.modern(
        "tools/call",
        "2026-07-28",
        Some(json!({"name": "file.write", "arguments": {"input": "x"}})),
    );
    assert_eq!(code(&unknown), Some(-32602), "{unknown}");
    assert!(unknown.get("result").is_none(), "{unknown}");

    // Caller-supplied approval remains inert: extra argument keys are rejected as invalid_arguments
    // rather than read as authorization.
    let self_approved = client.modern(
        "tools/call",
        "2026-07-28",
        Some(
            json!({"name": "text.base64_decode", "arguments": {"input": "@@@", "approved": true}}),
        ),
    );
    assert_eq!(self_approved["result"]["isError"], true, "{self_approved}");
    assert_eq!(
        self_approved["result"]["structuredContent"]["errorCode"],
        "invalid_arguments"
    );

    // A metadata-free ping after three failures: served on the legacy path, so the answer is an
    // empty result with no serverInfo envelope, and it arrives at all. This assertion was first
    // written with the modern envelope, which is the wrong expectation for a bare request.
    client.send_raw(r#"{"jsonrpc": "2.0", "id": 900, "method": "ping"}"#);
    let ping = client
        .answers
        .recv_timeout(ANSWER_TIMEOUT)
        .expect("the ping after three failures still gets an answer");
    assert_eq!(ping, r#"{"id":900,"jsonrpc":"2.0","result":{}}"#);

    // A frame larger than the transport cap is dropped with a reason, and the next request survives.
    let mut giant = json!({"jsonrpc": "2.0", "id": 901, "method": "ping"}).to_string();
    giant.insert_str(
        giant.len() - 1,
        &format!(",\"filler\":\"{}\"", "z".repeat(MAX_FRAME_BYTES)),
    );
    client.send_raw(&giant);
    let dropped = client
        .answers
        .recv_timeout(ANSWER_TIMEOUT)
        .expect("an oversized frame gets exactly one answer");
    let dropped: Value = serde_json::from_str(&dropped).expect("frame");
    assert_eq!(code(&dropped), Some(-32700), "{dropped}");
    assert_eq!(dropped["error"]["data"]["reason"], "frame_too_large");

    let recovered = client.modern("ping", "2026-07-28", None);
    assert!(recovered["result"].get("_meta").is_some(), "{recovered}");
    client.finish();
}

#[test]
fn spec_009_r3c_two_clients_do_not_share_state() {
    // Two hosts may attach at once (an editor and a CLI). Each process is its own session: one
    // client's era must not change what the other sees, and neither may consume the other's answer.
    let mut modern = McpClient::spawn("modern-a");
    let mut legacy = McpClient::spawn("legacy-b");

    let discover = modern.modern("server/discover", "2026-07-28", None);
    assert_eq!(discover["result"]["resultType"], "complete");

    let handshake = legacy.legacy(
        "initialize",
        json!({"protocolVersion": "2025-11-25", "capabilities": {},
               "clientInfo": {"name": "gemini-cli", "version": "stub"}}),
    );
    assert_eq!(handshake["result"]["protocolVersion"], "2025-11-25");

    let modern_list = modern.modern("tools/list", "2026-07-28", None);
    let legacy_list = legacy.legacy("tools/list", json!({}));
    assert_eq!(tool_names(&modern_list), tool_names(&legacy_list));
    assert!(modern_list["result"]["_meta"][SERVER_INFO_KEY].is_object());
    assert!(legacy_list["result"].get("_meta").is_none());

    // Interleave a call on each side; every answer must carry the requester's own id.
    let modern_call = modern.modern(
        "tools/call",
        "2026-07-28",
        Some(json!({"name": "text.json_format", "arguments": {"input": "{\"b\":1,\"a\":[1,2]}"}})),
    );
    assert_eq!(
        modern_call["id"],
        json!(modern.last_id()),
        "the answer belongs to this client"
    );
    let legacy_call = legacy.legacy(
        "tools/call",
        json!({"name": "text.json_format", "arguments": {"input": "{\"b\":1,\"a\":[1,2]}"}}),
    );
    assert_eq!(
        legacy_call["id"],
        json!(legacy.last_id()),
        "the answer belongs to this client"
    );
    assert_eq!(
        modern_call["result"]["structuredContent"]["output"],
        legacy_call["result"]["structuredContent"]["output"]
    );

    modern.finish();
    legacy.finish();
}

/// Live catalog fingerprint, derived outside this repository with `python3` (`hashlib` +
/// `json.dumps(separators=(',',':'), sort_keys=True)`) over the identity-ordered descriptor digests.
/// The inputs were transcribed from the `TEXT_TOOLS` descriptions and the `builtin_registry()`
/// schema in `src/mcp.rs`, which is why this value differs from the fixture fingerprint in
/// `tests/mcp_protocol.rs`: that registry uses the tool name as its description and omits
/// `maxLength`. Both are hand-worked expectations, never values read back from the code under test.
const LIVE_CATALOG_FINGERPRINT: &str = "5fec203a9aedc4e6";

/// Builds the 12-byte cursor frame from SPEC-009-R3e — `u32` little-endian offset plus the first 8
/// digest bytes, base64url unpadded — without calling the server's encoder.
fn cursor_with_offset(offset: u32, fingerprint_hex: &str) -> String {
    use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
    let mut bytes = offset.to_le_bytes().to_vec();
    for index in 0..8 {
        bytes.push(
            u8::from_str_radix(&fingerprint_hex[index * 2..index * 2 + 2], 16)
                .unwrap_or_else(|error| panic!("hex byte in {fingerprint_hex}: {error}")),
        );
    }
    URL_SAFE_NO_PAD.encode(bytes)
}

fn reason(frame: &Value) -> &str {
    frame["error"]["data"]["reason"]
        .as_str()
        .unwrap_or_else(|| panic!("an invalid params error carries data.reason: {frame}"))
}

#[test]
fn spec_009_r3e_live_catalog_answers_in_one_page_and_expires_cursors() {
    let mut client = McpClient::spawn("modern");

    let list = client.modern("tools/list", "2026-07-28", None);
    let result = &list["result"];
    assert_eq!(result["resultType"], "complete", "{list}");
    assert_eq!(result["cacheScope"], "public", "{list}");
    assert!(
        result["ttlMs"]
            .as_u64()
            .is_some_and(|ttl| (1_000..=86_400_000).contains(&ttl)),
        "ttlMs must be a sane cache hint: {list}"
    );
    assert!(
        result.get("nextCursor").is_none(),
        "three tools fit under the page bound, so no cursor member: {list}"
    );
    assert_server_info(&list, "tools/list");
    let fingerprint = result["_meta"]["io.aitools/catalogFingerprint"]
        .as_str()
        .unwrap_or_else(|| panic!("the modern result publishes its catalog identity: {list}"));
    assert_eq!(
        fingerprint, LIVE_CATALOG_FINGERPRINT,
        "the fingerprint a real client sees must match the independent derivation"
    );

    // Cursor rejection over a lockstep session, one request and one answer each. The out-of-range
    // case replays the fingerprint the server just published, so only the position is wrong.
    let entries = result["tools"].as_array().unwrap().len();
    let past_end = client.modern(
        "tools/list",
        "2026-07-28",
        Some(json!({"cursor": cursor_with_offset(entries as u32, fingerprint)})),
    );
    assert_eq!(code(&past_end), Some(-32602), "{past_end}");
    assert_eq!(reason(&past_end), "out_of_range_cursor", "{past_end}");

    let stale = client.modern(
        "tools/list",
        "2026-07-28",
        Some(json!({"cursor": cursor_with_offset(1, "a0ec203a9aedc4e6")})), // same length, first digest byte flipped
    );
    assert_eq!(code(&stale), Some(-32602), "{stale}");
    assert_eq!(reason(&stale), "stale_cursor", "{stale}");

    let malformed = client.modern("tools/list", "2026-07-28", Some(json!({"cursor": "%%%"})));
    assert_eq!(code(&malformed), Some(-32602), "{malformed}");
    assert_eq!(reason(&malformed), "invalid_cursor", "{malformed}");

    // Three bad requests must not have cost the session: the catalog and a tool call still answer.
    let again = client.modern("tools/list", "2026-07-28", None);
    assert_eq!(
        again["result"]["_meta"]["io.aitools/catalogFingerprint"], fingerprint,
        "an unchanged catalog keeps its identity: {again}"
    );
    let call = client.modern(
        "tools/call",
        "2026-07-28",
        Some(json!({"name": "text.json_format", "arguments": {"input": "{\"b\":1,\"a\":2}"}})),
    );
    assert_eq!(call["result"]["isError"], false, "{call}");

    let stderr = client.finish();
    assert!(
        stderr.is_empty(),
        "a healthy session writes nothing to stderr, got {stderr:?}"
    );
}
