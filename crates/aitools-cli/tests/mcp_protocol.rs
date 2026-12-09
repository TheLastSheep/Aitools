//! SPEC-009-R3b: bounded stdio framing and an explicit protocol version contract.
//!
//! Every case is fixed input producing fixed protocol output, asserted at the frame
//! boundary (`serve_mcp_frames`) or at the real subprocess boundary.

use std::io::{BufReader, Cursor, Read, Write};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use aitools_ai::hitl::PolicyGuard;
use aitools_ai::registry::{RegisteredTool, ToolRegistry, ToolSource};
use aitools_cli::{
    handle_mcp_request, read_bounded_frame, serve_mcp_frames, FrameRead, MAX_FRAME_BYTES,
    MAX_INPUT_BYTES, MAX_OUTPUT_BYTES, SUPPORTED_PROTOCOL_VERSIONS,
};
use aitools_core::RiskTier;
use serde_json::{json, Value};

/// Builds the three-tool registry used by the executable stdio surface.
///
/// @example let registry = registry_with_text_tools();
fn registry_with_text_tools() -> ToolRegistry {
    let mut registry = ToolRegistry::new();
    for name in [
        "text.json_format",
        "text.base64_encode",
        "text.base64_decode",
    ] {
        registry.register(RegisteredTool {
            name: name.into(),
            plugin_id: None,
            source: ToolSource::BuiltinOs,
            risk_tier: RiskTier::Tier0ReadOnly,
            description: name.into(),
            input_schema: json!({
                "type": "object",
                "properties": {"input": {"type": "string"}},
                "required": ["input"],
                "additionalProperties": false
            }),
            skill_markdown: None,
        });
    }
    registry
}

/// Runs one stdio session over `source` and returns the decoded frames plus the loop result.
///
/// @example let (frames, outcome) = serve("{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"ping\"}\n");
fn serve(source: &str) -> (Vec<Value>, aitools_cli::Result<()>) {
    serve_bytes(source.as_bytes())
}

/// Same loop, but fed raw bytes so a frame can carry invalid UTF-8.
fn serve_bytes(source: &[u8]) -> (Vec<Value>, aitools_cli::Result<()>) {
    let mut reader = BufReader::new(Cursor::new(source.to_vec()));
    let mut sink = Vec::new();
    let outcome = serve_mcp_frames(&mut reader, &mut sink);
    let text = String::from_utf8(sink).expect("stdout must stay valid UTF-8 protocol text");
    let frames = text
        .lines()
        .map(|line| {
            serde_json::from_str(line)
                .unwrap_or_else(|error| panic!("stdout line is not a JSON frame: {line}: {error}"))
        })
        .collect();
    (frames, outcome)
}

/// Requests `method` with a modern `_meta` block.
///
/// @example modern("2026-07-28", "server/discover", json!({"io.modelcontextprotocol/clientCapabilities": {}}))
fn modern(version: Value, method: &str, extra_meta: Value) -> Value {
    let mut meta = json!({"io.modelcontextprotocol/clientCapabilities": {}});
    if version != Value::Null {
        meta["io.modelcontextprotocol/protocolVersion"] = version;
    }
    for (key, value) in extra_meta.as_object().unwrap_or(&serde_json::Map::new()) {
        meta[key.clone()] = value.clone();
    }
    json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": {"_meta": meta}})
}

fn error_code(frame: &Value) -> i64 {
    frame["error"]["code"]
        .as_i64()
        .unwrap_or_else(|| panic!("frame carries no numeric error code: {frame}"))
}

/// The budgets are ordered input < result < frame; a change that collapses them fails to build.
const _: () = assert!(MAX_FRAME_BYTES > MAX_OUTPUT_BYTES && MAX_OUTPUT_BYTES > MAX_INPUT_BYTES);

#[test]
fn spec_009_r3b_frame_size_budgets_are_distinct() {
    // The 64 KiB tool-input budget is not a transport guard: framing has its own cap.
    assert_eq!(MAX_INPUT_BYTES, 64 * 1024, "tool input text budget");
    assert_eq!(MAX_OUTPUT_BYTES, 256 * 1024, "tool result text budget");
    assert_eq!(MAX_FRAME_BYTES, 1024 * 1024, "serialized frame budget");
    // The ordering is a property of the clause, checked at compile time below.
    assert!(
        [MAX_INPUT_BYTES, MAX_OUTPUT_BYTES, MAX_FRAME_BYTES].windows(2).all(|pair| pair[0] < pair[1]),
        "budgets must stay ordered and distinct: {MAX_INPUT_BYTES}, {MAX_OUTPUT_BYTES}, {MAX_FRAME_BYTES}"
    );
    assert_ne!(MAX_FRAME_BYTES, MAX_INPUT_BYTES);
    assert_eq!(
        SUPPORTED_PROTOCOL_VERSIONS,
        ["2026-07-28", "2025-11-25"],
        "newest advertised first"
    );
}

#[test]
fn spec_009_r3b_oversized_frame_is_dropped_and_the_next_request_still_works() {
    let oversized = format!("{}{}\n", "x".repeat(MAX_FRAME_BYTES + 4_096), "y");
    let mut reader = BufReader::new(Cursor::new(oversized.as_bytes().to_vec()));

    match read_bounded_frame(&mut reader) {
        Ok(FrameRead::Oversized {
            limit,
            discarded_bytes,
        }) => {
            assert_eq!(limit, MAX_FRAME_BYTES);
            assert!(
                discarded_bytes > MAX_FRAME_BYTES,
                "the whole oversized message is accounted for, got {discarded_bytes}"
            );
        }
        other => panic!("expected an oversized verdict, got {other:?}"),
    }

    // The next message is still readable after the drop, byte-for-byte.
    match read_bounded_frame(&mut reader) {
        Ok(FrameRead::Eof) => {}
        other => panic!("expected EOF after the discarded line, got {other:?}"),
    }

    let source = format!(
        "{}\n{}\n",
        "z".repeat(MAX_FRAME_BYTES + 1),
        json!({"jsonrpc": "2.0", "id": 7, "method": "ping"})
    );
    let (frames, outcome) = serve(&source);
    outcome.expect("an oversized frame is recoverable, not fatal");
    assert_eq!(frames.len(), 2, "{frames:?}");
    assert_eq!(error_code(&frames[0]), -32700);
    assert_eq!(frames[0]["id"], Value::Null);
    assert_eq!(frames[0]["error"]["data"]["reason"], "frame_too_large");
    assert_eq!(
        frames[0]["error"]["data"]["limitBytes"],
        MAX_FRAME_BYTES as u64
    );
    assert_eq!(frames[1]["id"], 7);
    assert_eq!(frames[1]["result"], json!({}));
}

#[test]
fn spec_009_r3b_truncated_final_frame_reports_once_then_stops() {
    let partial = json!({"jsonrpc": "2.0", "id": 1, "method": "ping"}).to_string();
    let mut reader = BufReader::new(Cursor::new(partial.as_bytes().to_vec()));
    match read_bounded_frame(&mut reader) {
        Ok(FrameRead::Truncated(text)) => assert_eq!(text, partial),
        other => panic!("expected a truncated verdict, got {other:?}"),
    }
    match read_bounded_frame(&mut reader) {
        Ok(FrameRead::Eof) => {}
        other => panic!("expected EOF after the truncated frame, got {other:?}"),
    }

    let (frames, outcome) = serve(&format!(
        "{}\n{}",
        json!({"jsonrpc": "2.0", "id": 2, "method": "ping"}),
        partial
    ));
    outcome.expect("EOF after a truncated frame is a clean stop");
    assert_eq!(frames.len(), 2, "{frames:?}");
    assert_eq!(frames[0]["id"], 2);
    assert_eq!(error_code(&frames[1]), -32700);
    assert_eq!(frames[1]["error"]["data"]["reason"], "unterminated_frame");
    assert_eq!(frames[1]["id"], Value::Null);
}

#[test]
fn spec_009_r3b_malformed_json_gets_a_parse_error_and_the_session_continues() {
    let source = format!(
        "{}\n{}\n{}\n",
        "this is not json {{{",
        json!({"jsonrpc": "2.0", "id": 11, "method": "tools/list"}),
        json!({"jsonrpc": "2.0", "id": 12, "method": "tools/call",
               "params": {"name": "text.base64_encode", "arguments": {"input": "hi"}}})
    );
    let (frames, outcome) = serve(&source);
    outcome.expect("a malformed frame must not remove the service");
    assert_eq!(frames.len(), 3, "{frames:?}");
    assert_eq!(error_code(&frames[0]), -32700);
    assert_eq!(frames[0]["id"], Value::Null);
    assert_eq!(frames[0]["error"]["data"]["reason"], "invalid_json");
    assert!(frames[0]["error"]["message"]
        .as_str()
        .is_some_and(|message| !message.is_empty()));
    assert!(frames[0]["error"]["message"]
        .as_str()
        .is_some_and(|message| !message.contains('\n')));
    assert_eq!(frames[1]["id"], 11);
    assert_eq!(frames[1]["result"]["tools"].as_array().unwrap().len(), 3);
    assert_eq!(frames[2]["result"]["structuredContent"]["output"], "aGk=");

    // Undecodable bytes are refused instead of repaired: a lossy U+FFFD would otherwise
    // reach the JSON parser as if it were the client's text.
    let mut raw = b"{\"jsonrpc\": \"2.0\", \"id\": 21, \"method\": \"ping\"}\n".to_vec();
    raw.extend_from_slice(&[0xff, 0xfe, b'x', b'\n']);
    raw.extend_from_slice(
        json!({"jsonrpc": "2.0", "id": 22, "method": "ping"})
            .to_string()
            .as_bytes(),
    );
    raw.push(b'\n');
    let (frames, outcome) = serve_bytes(&raw);
    outcome.expect("undecodable bytes are a recoverable frame error");
    assert_eq!(frames.len(), 3, "{frames:?}");
    assert_eq!(error_code(&frames[1]), -32700);
    assert_eq!(frames[1]["error"]["data"]["reason"], "invalid_utf8");
    assert_eq!(frames[1]["error"]["data"]["byteCount"], 4);
    assert_eq!(frames[0]["id"], 21);
    assert_eq!(frames[2]["id"], 22);
    assert_eq!(frames[2]["result"], json!({}));
}

#[test]
fn spec_009_r3b_envelope_violations_return_invalid_request() {
    let cases: &[(&str, Value)] = &[
        (r#"{"id":1,"method":"ping"}"#, json!(1)),
        (r#"{"jsonrpc":"2.0","id":2}"#, json!(2)),
        (r#"{"jsonrpc":"1.0","id":3,"method":"ping"}"#, json!(3)),
        (r#"{"jsonrpc":"2.0","id":4,"method":""}"#, json!(4)),
        (r#"{"jsonrpc":"2.0","id":5,"method":42}"#, json!(5)),
        (
            r#"{"jsonrpc":"2.0","id":6,"method":"ping","params":"x"}"#,
            json!(6),
        ),
        // An unusable id is never echoed back.
        (r#"{"jsonrpc":"2.0","id":[1],"method":"ping"}"#, Value::Null),
        (
            r#"{"jsonrpc":"2.0","id":true,"method":"ping"}"#,
            Value::Null,
        ),
        (r#"{"jsonrpc":"2.0","id":1.5,"method":"ping"}"#, Value::Null),
        (
            r#"{"jsonrpc":"2.0","id":null,"method":"ping"}"#,
            Value::Null,
        ),
        // A batch array is not a single MCP message.
        (r#"[{"jsonrpc":"2.0","id":7,"method":"ping"}]"#, Value::Null),
        (r#""just a string""#, Value::Null),
        ("42", Value::Null),
        ("null", Value::Null),
    ];

    for (line, expected_id) in cases {
        let (frames, outcome) = serve(&format!("{line}\n"));
        let first = &frames[0];
        if let Err(error) = outcome {
            panic!("{line} must be recoverable, got {error}");
        }
        assert_eq!(frames.len(), 1, "{line} produced {frames:?}");
        assert_eq!(error_code(first), -32600, "{line} -> {first}");
        assert_eq!(first["id"], *expected_id, "{line} -> {first}");
        assert!(first.get("result").is_none(), "{line} -> {first}");
        assert!(
            first["error"]["data"]["reason"].is_string(),
            "{line} -> {first}"
        );
    }
}

#[test]
fn spec_009_r3b_duplicate_fields_yield_exactly_one_response() {
    let (frames, outcome) = serve(&format!(
        "{}\n{}\n",
        r#"{"jsonrpc":"2.0","id":1,"id":9,"method":"ping","method":"ping"}"#,
        r#"{"jsonrpc":"1.0","jsonrpc":"2.0","id":3,"method":"ping"}"#
    ));
    outcome.expect("duplicate members are not fatal");
    assert_eq!(frames.len(), 2, "one response per frame, got {frames:?}");
    // serde_json keeps the last duplicate member; the frame count and ids prove it.
    assert_eq!(frames[0]["id"], 9);
    assert_eq!(frames[0]["result"], json!({}));
    assert_eq!(frames[1]["id"], 3);
    assert_eq!(frames[1]["result"], json!({}));
}

#[test]
fn spec_009_r3b_notifications_never_receive_a_response() {
    let (frames, outcome) = serve(&format!(
        "{}\n{}\n{}\n{}\n",
        json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
        json!({"jsonrpc": "2.0", "method": "notifications/cancelled", "params": {"requestId": 1}}),
        json!({"jsonrpc": "2.0", "method": "notifications/totally_unknown"}),
        json!({"jsonrpc": "2.0", "id": 21, "method": "ping"})
    ));
    outcome.unwrap();
    assert_eq!(frames.len(), 1, "only the request answers, got {frames:?}");
    assert_eq!(frames[0]["id"], 21);

    // A modern-era notification is silent too, even though its _meta is valid.
    let mut note = modern(json!("2026-07-28"), "notifications/progress", json!({}));
    note.as_object_mut().unwrap().remove("id");
    let (frames, outcome) = serve(&format!("{}\n", note));
    outcome.unwrap();
    assert!(
        frames.is_empty(),
        "notifications answer nothing, got {frames:?}"
    );
}

#[test]
fn spec_009_r3b_modern_request_requires_per_meta_fields() {
    let registry = registry_with_text_tools();
    let guard = PolicyGuard::new();

    // Version present, capabilities absent.
    let response = handle_mcp_request(
        &registry,
        &guard,
        &json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list",
                "params": {"_meta": {"io.modelcontextprotocol/protocolVersion": "2026-07-28"}}}),
    )
    .expect("a request must be answered");
    assert_eq!(error_code(&response), -32602, "{response}");
    assert_eq!(
        response["error"]["data"]["reason"],
        "io.modelcontextprotocol/clientCapabilities"
    );

    // Capabilities present, version absent: still modern, still rejected.
    let response = handle_mcp_request(
        &registry,
        &guard,
        &json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list",
                "params": {"_meta": {"io.modelcontextprotocol/clientCapabilities": {}}}}),
    )
    .unwrap();
    assert_eq!(error_code(&response), -32602, "{response}");
    assert_eq!(
        response["error"]["data"]["reason"],
        "io.modelcontextprotocol/protocolVersion"
    );

    // Wrong types are named, not silently downgraded.
    for (id, meta) in [
        (
            3,
            json!({"io.modelcontextprotocol/protocolVersion": 20260728,
                   "io.modelcontextprotocol/clientCapabilities": {}}),
        ),
        (
            4,
            json!({"io.modelcontextprotocol/protocolVersion": "2026-07-28",
                   "io.modelcontextprotocol/clientCapabilities": "tools"}),
        ),
    ] {
        let response = handle_mcp_request(
            &registry,
            &guard,
            &json!({"jsonrpc": "2.0", "id": id, "method": "ping", "params": {"_meta": meta}}),
        )
        .unwrap();
        assert_eq!(error_code(&response), -32602, "{id} -> {response}");
        assert_eq!(response["id"], id);
    }

    // A non-object _meta is a params problem.
    let response = handle_mcp_request(
        &registry,
        &guard,
        &json!({"jsonrpc": "2.0", "id": 5, "method": "ping", "params": {"_meta": "nope"}}),
    )
    .unwrap();
    assert_eq!(error_code(&response), -32602, "{response}");
    assert_eq!(response["error"]["data"]["reason"], "_meta_must_be_object");

    // An unrelated _meta (legacy progressToken only) stays on the legacy path.
    let response = handle_mcp_request(
        &registry,
        &guard,
        &json!({"jsonrpc": "2.0", "id": 6, "method": "tools/list",
                "params": {"_meta": {"progressToken": "p1"}}}),
    )
    .unwrap();
    assert_eq!(
        response["result"]["tools"].as_array().unwrap().len(),
        3,
        "{response}"
    );
}

#[test]
fn spec_009_r3b_unsupported_modern_version_returns_the_supported_list() {
    let registry = registry_with_text_tools();
    let guard = PolicyGuard::new();

    for method in ["tools/list", "server/discover", "tools/call", "ping"] {
        let response = handle_mcp_request(
            &registry,
            &guard,
            &modern(json!("1900-01-01"), method, json!({})),
        )
        .unwrap_or_else(|| panic!("{method} must answer a request"));
        assert_eq!(error_code(&response), -32022, "{method} -> {response}");
        assert_eq!(response["id"], 1);
        assert_eq!(
            response["error"]["data"]["requested"], "1900-01-01",
            "{method}"
        );
        assert_eq!(
            response["error"]["data"]["supported"],
            json!(SUPPORTED_PROTOCOL_VERSIONS),
            "{method} must list what it can speak"
        );
        assert!(response.get("result").is_none());
        assert!(response["error"]["message"]
            .as_str()
            .is_some_and(|message| message.contains("Unsupported protocol version")));
    }

    // A known-but-unallocated future version is refused the same way.
    let response = handle_mcp_request(
        &registry,
        &guard,
        &modern(json!("2027-01-01"), "tools/list", json!({})),
    )
    .unwrap();
    assert_eq!(error_code(&response), -32022, "{response}");
    assert_eq!(response["error"]["data"]["requested"], "2027-01-01");

    // Reserved legacy codes from earlier revisions must never appear.
    let (frames, _) = serve(&format!(
        "{}\n{}\n{}\n",
        json!({"jsonrpc": "2.0", "id": 1, "method": "resources/read",
               "params": {"uri": "aitools://harness"}}),
        json!({"jsonrpc": "2.0", "id": 3, "method": "completion/complete"}),
        json!({"jsonrpc": "2.0", "id": 4, "method": "prompts/list"})
    ));
    for frame in &frames {
        assert_ne!(error_code(frame), -32002, "{frame}");
        assert_ne!(error_code(frame), -32042, "{frame}");
        assert_eq!(error_code(frame), -32601, "{frame}");
    }
}

#[test]
fn spec_009_r3b_server_discover_advertises_versions_and_identity() {
    let registry = registry_with_text_tools();
    let guard = PolicyGuard::new();
    let response = handle_mcp_request(
        &registry,
        &guard,
        &modern(json!("2026-07-28"), "server/discover", json!({})),
    )
    .expect("servers MUST implement server/discover");

    assert_eq!(response["id"], 1);
    let result = &response["result"];
    assert_eq!(result["resultType"], "complete", "{response}");
    assert_eq!(
        result["supportedVersions"],
        json!(SUPPORTED_PROTOCOL_VERSIONS)
    );
    assert_eq!(result["capabilities"], json!({"tools": {}}));
    assert!(
        result["ttlMs"]
            .as_u64()
            .is_some_and(|ttl| ttl > 0 && ttl <= 86_400_000),
        "a positive bounded cache hint, got {}",
        result["ttlMs"]
    );
    assert_eq!(result["cacheScope"], "public");
    assert_eq!(
        result["_meta"]["io.modelcontextprotocol/serverInfo"]["name"],
        "aitools"
    );
    assert_eq!(
        result["_meta"]["io.modelcontextprotocol/serverInfo"]["version"],
        env!("CARGO_PKG_VERSION")
    );
    // The handshake version field belongs to the legacy era only.
    assert!(result.get("protocolVersion").is_none(), "{response}");

    // On the legacy path the same method is unknown, which is exactly what a
    // 2026-07-28 client uses to detect a legacy server during its probe.
    let legacy = handle_mcp_request(
        &registry,
        &guard,
        &json!({"jsonrpc": "2.0", "id": 2, "method": "server/discover"}),
    )
    .unwrap();
    assert_eq!(error_code(&legacy), -32601, "{legacy}");
}

#[test]
fn spec_009_r3b_initialize_is_rejected_in_the_modern_era() {
    let registry = registry_with_text_tools();
    let guard = PolicyGuard::new();
    let response = handle_mcp_request(
        &registry,
        &guard,
        &modern(json!("2026-07-28"), "initialize", json!({})),
    )
    .expect("a request must be answered");
    assert_eq!(error_code(&response), -32601, "{response}");
    assert!(response["error"]["message"]
        .as_str()
        .is_some_and(|message| message.contains("server/discover")));

    // A modern result carries server identity; a legacy result must not invent it.
    let modern_list = handle_mcp_request(
        &registry,
        &guard,
        &modern(json!("2026-07-28"), "tools/list", json!({})),
    )
    .unwrap();
    assert_eq!(
        modern_list["result"]["_meta"]["io.modelcontextprotocol/serverInfo"]["name"], "aitools",
        "{modern_list}"
    );
    let legacy_list = handle_mcp_request(
        &registry,
        &guard,
        &json!({"jsonrpc": "2.0", "id": 3, "method": "tools/list"}),
    )
    .unwrap();
    assert!(
        legacy_list["result"].get("_meta").is_none(),
        "{legacy_list}"
    );
}

#[test]
fn spec_009_r3b_legacy_initialize_negotiates_the_handshake_version() {
    let registry = registry_with_text_tools();
    let guard = PolicyGuard::new();
    let initialize = |version: &str, params: Value| {
        handle_mcp_request(
            &registry,
            &guard,
            &json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": params}),
        )
        .unwrap_or_else(|| panic!("initialize({version}) must answer"))
    };

    let supported = initialize(
        "2025-11-25",
        json!({"protocolVersion": "2025-11-25", "capabilities": {},
               "clientInfo": {"name": "fixture", "version": "1"}}),
    );
    assert_eq!(
        supported["result"]["protocolVersion"], "2025-11-25",
        "a supported version is echoed, got {supported}"
    );
    assert_eq!(supported["result"]["serverInfo"]["name"], "aitools");
    assert_eq!(supported["result"]["capabilities"], json!({"tools": {}}));

    // An unsupported legacy request is substituted, not echoed and not an error.
    for asked in ["2024-11-05", "2025-06-18", "2026-07-28-vendor-draft"] {
        let response = initialize(
            asked,
            json!({"protocolVersion": asked, "capabilities": {},
                   "clientInfo": {"name": "fixture", "version": "1"}}),
        );
        assert_eq!(
            response["result"]["protocolVersion"], "2025-11-25",
            "{asked} -> {response}"
        );
        assert!(response.get("error").is_none(), "{asked} -> {response}");
    }

    // Required initialize members are enforced.
    for (label, params) in [
        (
            "protocolVersion",
            json!({"capabilities": {}, "clientInfo": {"name": "n", "version": "v"}}),
        ),
        (
            "capabilities",
            json!({"protocolVersion": "2025-11-25", "clientInfo": {"name": "n", "version": "v"}}),
        ),
        (
            "clientInfo",
            json!({"protocolVersion": "2025-11-25", "capabilities": {}}),
        ),
    ] {
        let response = initialize(label, params);
        assert_eq!(error_code(&response), -32602, "{label} -> {response}");
        assert_eq!(response["error"]["data"]["reason"], label, "{response}");
    }
}

#[test]
fn spec_009_r3b_ping_returns_an_empty_result_on_both_eras() {
    let registry = registry_with_text_tools();
    let guard = PolicyGuard::new();
    let legacy = handle_mcp_request(
        &registry,
        &guard,
        &json!({"jsonrpc": "2.0", "id": 1, "method": "ping"}),
    )
    .expect("ping is a request");
    assert_eq!(legacy["result"], json!({}), "{legacy}");
    assert!(legacy.get("error").is_none(), "{legacy}");

    let modern_ping = handle_mcp_request(
        &registry,
        &guard,
        &modern(json!("2026-07-28"), "ping", json!({})),
    )
    .expect("ping is a request");
    assert!(
        modern_ping["result"].get("resultType").is_none(),
        "{modern_ping}"
    );
    assert_eq!(
        modern_ping["result"]
            .as_object()
            .expect("ping result is an object")
            .iter()
            .filter(|(key, _)| *key != "_meta")
            .count(),
        0,
        "the modern ping result stays empty apart from server identity, got {modern_ping}"
    );
}

#[test]
fn spec_009_r3b_stdout_holds_only_complete_protocol_frames() {
    let source = format!(
        "\n   \nnull\n{{bad json\n{}\n{}\n{}\n{}\n{}\n{}\n",
        json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
        json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"}),
        modern(json!("2026-07-28"), "server/discover", json!({})),
        json!({"jsonrpc": "2.0", "id": 2, "method": "tools/call",
               "params": {"name": "text.json_format", "arguments": {"input": "{\"a\":1}"}}}),
        "q".repeat(MAX_FRAME_BYTES + 8),
        json!({"jsonrpc": "2.0", "id": 3, "method": "ping"}),
    );
    let mut reader = BufReader::new(Cursor::new(source.as_bytes().to_vec()));
    let mut sink = Vec::new();
    serve_mcp_frames(&mut reader, &mut sink).expect("the session survives every bad frame");
    let text = String::from_utf8(sink).expect("frames are UTF-8");

    let allowed = [-32700_i64, -32600, -32601, -32602, -32603, -32022];
    let mut answered = 0;
    for line in text.lines() {
        assert!(!line.is_empty() && !line.contains('\n'));
        let frame: Value = serde_json::from_str(line)
            .unwrap_or_else(|error| panic!("non-protocol stdout content {line:?}: {error}"));
        assert_eq!(frame["jsonrpc"], "2.0", "{frame}");
        assert!(
            frame.get("id").is_some(),
            "every response echoes an id field: {frame}"
        );
        let has_result = frame.get("result").is_some();
        let has_error = frame.get("error").is_some();
        assert!(
            has_result ^ has_error,
            "exactly one of result/error: {frame}"
        );
        if has_error {
            assert!(allowed.contains(&error_code(&frame)), "{frame}");
        }
        answered += 1;
    }
    // Seven answers: null, bad json, tools/list, discover, tools/call, frame_too_large, ping.
    // The two blank frames and the notification produce nothing.
    assert_eq!(answered, 7, "{text}");
    assert_eq!(&text[..1], "{");
    assert!(text.ends_with('\n'), "each frame is newline terminated");
}

#[test]
fn spec_009_r3b_real_subprocess_survives_oversized_and_malformed_input() {
    let mut child: Child = Command::new(env!("CARGO_BIN_EXE_aitools"))
        .args(["mcp", "serve"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("the CLI binary starts");

    let mut stdin = child.stdin.take().unwrap();
    let payload = format!(
        "{}\n{}\n{}\n{}\n{}\n{}\n{}\n{}\n{}",
        "!!! not json !!!",
        "w".repeat(MAX_FRAME_BYTES + 64),
        json!({"jsonrpc": "2.0", "id": 1, "method": "initialize",
               "params": {"protocolVersion": "2025-11-25", "capabilities": {},
                          "clientInfo": {"name": "fixture", "version": "1"}}}),
        json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
        json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"}),
        json!({"jsonrpc": "2.0", "id": 3, "method": "tools/call",
               "params": {"name": "text.base64_encode", "arguments": {"input": "你好"}}}),
        json!({"jsonrpc": "2.0", "id": 4, "method": "server/discover", "params": {}}),
        json!({"jsonrpc": "2.0", "id": 5, "method": "ping"}),
        r#"{"jsonrpc": "2.0", "id": 6, "method": "#
    );
    // No trailing newline on the last frame: the process must report it and still exit cleanly.
    stdin.write_all(payload.as_bytes()).unwrap();
    stdin.flush().unwrap();
    drop(stdin);

    let mut stdout = child.stdout.take().unwrap();
    let mut stderr = child.stderr.take().unwrap();
    let (tx, rx) = mpsc::channel();
    let out_tx = tx.clone();
    let out_reader = thread::spawn(move || {
        let mut buffer = String::new();
        stdout.read_to_string(&mut buffer).unwrap();
        out_tx.send(("stdout", buffer)).unwrap();
    });
    let err_tx = tx.clone();
    let err_reader = thread::spawn(move || {
        let mut buffer = String::new();
        stderr.read_to_string(&mut buffer).unwrap();
        err_tx.send(("stderr", buffer)).unwrap();
    });
    drop(tx);

    let deadline = Instant::now() + Duration::from_secs(20);
    let exit = loop {
        if let Some(exit) = child.try_wait().unwrap() {
            break exit;
        }
        if Instant::now() > deadline {
            let _ = child.kill();
            panic!("the stdio server did not exit within 20 s of EOF — it is hung or waiting on a read");
        }
        thread::sleep(Duration::from_millis(20));
    };
    let mut captured = vec![];
    while let Ok(pair) = rx.recv_timeout(Duration::from_secs(5)) {
        captured.push(pair);
    }
    out_reader.join().unwrap();
    err_reader.join().unwrap();
    let text = |name: &str| -> String {
        captured
            .iter()
            .find(|(key, _)| *key == name)
            .map(|(_, value)| value.clone())
            .unwrap_or_default()
    };
    let stdout_text = text("stdout");
    let stderr_text = text("stderr");
    assert!(
        exit.success(),
        "clean EOF must exit 0, got {exit}; stderr: {stderr_text}"
    );

    let frames: Vec<Value> = stdout_text
        .lines()
        .map(|line| {
            serde_json::from_str(line)
                .unwrap_or_else(|error| panic!("stdout carried {line:?}: {error}"))
        })
        .collect();
    // malformed, oversized, initialize, tools/list, tools/call, discover(-32601), ping,
    // truncated. The notification in the middle of the run is the only silent input.
    assert_eq!(frames.len(), 8, "{stdout_text}");
    assert_eq!(error_code(&frames[0]), -32700);
    assert_eq!(frames[0]["error"]["data"]["reason"], "invalid_json");
    assert_eq!(error_code(&frames[1]), -32700);
    assert_eq!(frames[1]["error"]["data"]["reason"], "frame_too_large");
    assert_eq!(frames[2]["result"]["protocolVersion"], "2025-11-25");
    assert_eq!(frames[3]["result"]["tools"].as_array().unwrap().len(), 3);
    assert_eq!(
        frames[4]["result"]["structuredContent"]["output"],
        "5L2g5aW9"
    );
    assert_eq!(
        error_code(&frames[5]),
        -32601,
        "legacy server/discover probe"
    );
    assert_eq!(frames[6]["result"], json!({}));
    assert_eq!(error_code(&frames[7]), -32700);
    assert_eq!(frames[7]["error"]["data"]["reason"], "unterminated_frame");

    for line in stderr_text.lines() {
        let trimmed = line.trim();
        assert!(
            !(trimmed.starts_with('{')
                && serde_json::from_str::<Value>(trimmed)
                    .is_ok_and(|value| value["jsonrpc"].is_string())),
            "protocol frames belong on stdout only, stderr carried {trimmed:?}"
        );
    }
}

/// Catalog fingerprint for `registry_with_text_tools()`, derived **outside this repository**:
/// SHA-256 over the identity-ordered `tool_id + ':' + descriptor_version` lines, where each
/// `descriptor_version` is SHA-256 over the compact, key-sorted canonical JSON of that tool
/// (`python3` + `hashlib`/`json.dumps(separators=(',',':'), sort_keys=True)`). It is a hand-worked
/// expectation, not a value produced by the code under test.
const FIXTURE_CATALOG_FINGERPRINT: &str = "0964d40d90549b3d";

/// Parses the 8 hex bytes the clause puts inside a cursor. std `from_str_radix`, so decoding the
/// expectation never leans on the implementation's own digest rendering.
fn digest_prefix(text: &str) -> [u8; 8] {
    assert_eq!(
        text.len(),
        16,
        "a fingerprint prefix is 8 hex bytes: {text}"
    );
    let mut out = [0u8; 8];
    for (index, slot) in out.iter_mut().enumerate() {
        *slot = u8::from_str_radix(&text[index * 2..index * 2 + 2], 16)
            .unwrap_or_else(|error| panic!("hex byte in {text}: {error}"));
    }
    out
}

/// Builds a cursor exactly as SPEC-009-R3e describes it: `u32` little-endian offset followed by the
/// first 8 digest bytes, base64url without padding. Hand-built so a broken encoder cannot agree with
/// a broken decoder inside the same test.
fn hand_cursor(offset: u32, fingerprint_prefix_hex: &str) -> String {
    use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
    let mut bytes = offset.to_le_bytes().to_vec();
    bytes.extend_from_slice(&digest_prefix(fingerprint_prefix_hex));
    URL_SAFE_NO_PAD.encode(bytes)
}

/// `tools/list` with `params.cursor`. `version` of `None` keeps the request legacy-era. The cursor
/// belongs in `params`, never in `_meta`, so the frame is written out here instead of via `modern`.
fn tools_list_with_cursor(version: Option<&str>, cursor: Value) -> Value {
    let mut request =
        json!({"jsonrpc": "2.0", "id": 9, "method": "tools/list", "params": {"cursor": cursor}});
    if let Some(version) = version {
        request["params"]["_meta"] = json!({
            "io.modelcontextprotocol/protocolVersion": version,
            "io.modelcontextprotocol/clientCapabilities": {}
        });
    }
    request
}

#[test]
fn spec_009_r3e_tools_list_advertises_the_cache_contract_and_fingerprint() {
    let registry = registry_with_text_tools();
    let guard = PolicyGuard::new();
    let ask = || {
        handle_mcp_request(
            &registry,
            &guard,
            &modern(json!("2026-07-28"), "tools/list", json!({})),
        )
        .expect("tools/list must be answered")
    };
    let response = ask();
    let result = &response["result"];

    assert_eq!(
        result["resultType"], "complete",
        "a full page is a complete result: {response}"
    );
    assert_eq!(
        result["cacheScope"], "public",
        "the catalog is not per-user: {response}"
    );
    let ttl_ms = result["ttlMs"]
        .as_u64()
        .unwrap_or_else(|| panic!("ttlMs must be a number: {response}"));
    assert!(
        (1_000..=86_400_000).contains(&ttl_ms),
        "ttlMs outside the sane window: {ttl_ms}"
    );
    assert!(
        result.get("nextCursor").is_none(),
        "a catalog at or below the page bound must carry no cursor member at all: {response}"
    );

    // The fixture registers json_format, base64_encode, base64_decode; identity order is the reverse.
    let names: Vec<&str> = result["tools"]
        .as_array()
        .expect("tools is an array")
        .iter()
        .map(|tool| tool["name"].as_str().expect("named tool"))
        .collect();
    assert_eq!(
        names,
        [
            "text.base64_decode",
            "text.base64_encode",
            "text.json_format"
        ],
        "{response}"
    );

    // The fingerprint is computed over identity-ordered descriptor digests, so it pins the ordering
    // as well as the hashing: a registry-order leak or a changed schema changes this literal.
    assert_eq!(
        result["_meta"]["io.aitools/catalogFingerprint"], FIXTURE_CATALOG_FINGERPRINT,
        "the published fingerprint must equal the independently derived one: {response}"
    );
    assert_eq!(
        ask()["result"]["_meta"]["io.aitools/catalogFingerprint"],
        FIXTURE_CATALOG_FINGERPRINT,
        "the same catalog must produce the same fingerprint twice"
    );
}

#[test]
fn spec_009_r3e_a_legacy_tools_list_keeps_the_2025_shape() {
    let registry = registry_with_text_tools();
    let guard = PolicyGuard::new();
    let legacy = handle_mcp_request(
        &registry,
        &guard,
        &json!({"jsonrpc": "2.0", "id": 4, "method": "tools/list"}),
    )
    .expect("tools/list must be answered");
    let result = &legacy["result"];
    assert_eq!(result["tools"].as_array().unwrap().len(), 3, "{legacy}");
    for modern_only in ["resultType", "ttlMs", "cacheScope", "nextCursor", "_meta"] {
        assert!(
            result.get(modern_only).is_none(),
            "the 2025-11-25 result shape has no {modern_only}: {result}"
        );
    }

    // An explicit null cursor means "first page", not "invalid cursor", on both eras.
    for version in [Some("2026-07-28"), None] {
        let response = handle_mcp_request(
            &registry,
            &guard,
            &tools_list_with_cursor(version, Value::Null),
        )
        .expect("tools/list must be answered");
        assert!(
            response.get("error").is_none(),
            "an absent cursor is the first page: {response}"
        );
        assert_eq!(
            response["result"]["tools"].as_array().unwrap().len(),
            3,
            "{response}"
        );
    }
}

#[test]
fn spec_009_r3e_malformed_cursors_are_invalid_cursor_not_page_one() {
    let registry = registry_with_text_tools();
    let guard = PolicyGuard::new();
    let cases: [(&str, Value); 5] = [
        ("not_a_string", json!(42)),
        ("empty_string", json!("")),
        ("not_base64url", json!("@@@@")),
        ("too_short", json!("aGVsbG8")), // 5 bytes, a cursor is 12
        ("too_long", json!("aGVsbG8gd29ybGQhY2hlY2t0aGlz")), // 20 bytes
    ];
    for (label, cursor) in cases {
        for version in [Some("2026-07-28"), None] {
            let response = handle_mcp_request(
                &registry,
                &guard,
                &tools_list_with_cursor(version, cursor.clone()),
            )
            .unwrap_or_else(|| panic!("[{label}/{version:?}] a cursor must be answered"));
            assert_eq!(
                error_code(&response),
                -32602,
                "[{label}/{version:?}] {response}"
            );
            assert_eq!(
                response["error"]["data"]["reason"], "invalid_cursor",
                "[{label}/{version:?}] a malformed cursor is a encoding problem, not a moved catalog: {response}"
            );
            assert!(
                response.get("result").is_none(),
                "[{label}/{version:?}] a rejected cursor must not also serve a page: {response}"
            );
        }
    }
}

#[test]
fn spec_009_r3e_a_foreign_fingerprint_cursor_is_reported_as_stale() {
    let registry = registry_with_text_tools();
    let guard = PolicyGuard::new();
    // Well-formed 12 bytes, but the catalog identity it carries is not this one: the leading digest
    // byte is flipped. The catalog has 3 entries, so offset 64 would also be past the end — a stale
    // cursor must be reported as stale, never as an empty final page.
    let foreign = hand_cursor(64, "f664d40d90549b3d");
    for version in [Some("2026-07-28"), None] {
        let response = handle_mcp_request(
            &registry,
            &guard,
            &tools_list_with_cursor(version, json!(foreign.clone())),
        )
        .expect("tools/list must be answered");
        assert_eq!(error_code(&response), -32602, "[{version:?}] {response}");
        assert_eq!(
            response["error"]["data"]["reason"], "stale_cursor",
            "[{version:?}] a cursor from another catalog must say the catalog moved: {response}"
        );
        assert!(response.get("result").is_none(), "[{version:?}] {response}");
    }
}
