//! SPEC-009-R3a: the MCP boundary must execute real tools without trusting caller approval.

use std::io::Write;
use std::process::{Command, Stdio};

use aitools_ai::hitl::PolicyGuard;
use aitools_ai::registry::{RegisteredTool, ToolRegistry, ToolSource};
use aitools_cli::handle_mcp_request;
use aitools_core::RiskTier;
use serde_json::{json, Value};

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

fn call(registry: &ToolRegistry, name: &str, args: Value) -> Value {
    handle_mcp_request(
        registry,
        &PolicyGuard::new(),
        &json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call",
            "params": {"name": name, "arguments": args}}),
    )
    .unwrap()
}

fn assert_tool_error(response: &Value, code: &str) {
    assert_eq!(response["result"]["isError"], true, "{response}");
    assert_eq!(response["result"]["structuredContent"]["errorCode"], code);
    assert_eq!(response["result"]["content"][0]["type"], "text");
    assert!(response["result"]["content"][0]["text"]
        .as_str()
        .is_some_and(|text| !text.is_empty()));
}

#[test]
fn spec_009_r3a_caller_cannot_self_approve() {
    let mut registry = ToolRegistry::new();
    registry.register_builtin_os_defaults();
    registry.register_mcp_tool("remote", "write", "external effect", json!({}), None);
    for name in ["os.clipboard.write", "mcp.remote.write"] {
        let response = handle_mcp_request(
            &registry,
            &PolicyGuard::new(),
            &json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call",
                "params": {"name": name, "arguments": {"text": "fixture"}, "approved": true}}),
        )
        .unwrap();
        assert_tool_error(&response, "confirmation_required");
    }
}

#[test]
fn spec_009_r3a_unimplemented_tools_never_report_success() {
    let mut registry = ToolRegistry::new();
    registry.register_builtin_os_defaults();
    let guard = PolicyGuard::new();
    guard.approve_for_session("os.apps.launch");
    for name in ["os.clipboard.read", "os.files.find", "os.apps.launch"] {
        let response = handle_mcp_request(
            &registry,
            &guard,
            &json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call",
                "params": {"name": name, "arguments": {}}}),
        )
        .unwrap();
        assert_tool_error(&response, "unsupported_capability");
    }
}

#[test]
fn spec_009_r3a_catalog_and_execution_match() {
    let mut registry = registry_with_text_tools();
    registry.register_builtin_os_defaults();
    for i in 0..20 {
        registry.register_mcp_tool(&format!("unavailable-{i}"), "op", "noise", json!({}), None);
    }
    let response = handle_mcp_request(
        &registry,
        &PolicyGuard::new(),
        &json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"}),
    )
    .unwrap();
    let tools = response["result"]["tools"].as_array().unwrap();
    let names: Vec<_> = tools
        .iter()
        .map(|tool| tool["name"].as_str().unwrap())
        .collect();
    assert_eq!(
        names,
        [
            "text.base64_decode",
            "text.base64_encode",
            "text.json_format"
        ]
    );
    for (name, input, expected) in [
        (
            "text.json_format",
            r#"{"n":9007199254740993,"n":2}"#,
            "{\n  \"n\": 9007199254740993,\n  \"n\": 2\n}",
        ),
        ("text.base64_encode", "你好", "5L2g5aW9"),
        ("text.base64_decode", "5L2g5aW9", "你好"),
        ("text.base64_encode", "", ""),
    ] {
        let result = call(&registry, name, json!({"input": input}));
        assert_eq!(result["result"]["isError"], false, "{name}: {result}");
        assert_eq!(
            result["result"]["structuredContent"],
            json!({"output": expected})
        );
        let text: Value =
            serde_json::from_str(result["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(text, result["result"]["structuredContent"]);
    }
}

#[test]
fn spec_009_r3a_validates_arguments_and_limits() {
    let registry = registry_with_text_tools();
    for args in [
        json!({}),
        json!({"input": 2}),
        json!({"input": "hi", "approved": true}),
    ] {
        assert_tool_error(
            &call(&registry, "text.base64_encode", args),
            "invalid_arguments",
        );
    }
    for (name, input) in [
        ("text.json_format", "{"),
        ("text.base64_decode", "***"),
        ("text.base64_decode", "/w=="),
    ] {
        assert_tool_error(
            &call(&registry, name, json!({"input": input})),
            "tool_execution_error",
        );
    }
    assert_tool_error(
        &call(
            &registry,
            "text.base64_encode",
            json!({"input": "é".repeat(32_769)}),
        ),
        "input_too_large",
    );
    assert_eq!(
        call(
            &registry,
            "text.base64_encode",
            json!({"input": "é".repeat(32_768)})
        )["result"]["isError"],
        false
    );
    let nested = format!("{}{}", "[".repeat(400), "]".repeat(400));
    assert_tool_error(
        &call(&registry, "text.json_format", json!({"input": nested})),
        "output_too_large",
    );

    for params in [
        json!({}),
        json!({"name": 2}),
        json!({"name": "not.registered"}),
        json!({"name": "text.json_format", "arguments": []}),
    ] {
        let response = handle_mcp_request(
            &registry,
            &PolicyGuard::new(),
            &json!({
                "jsonrpc": "2.0", "id": "invalid", "method": "tools/call", "params": params
            }),
        )
        .unwrap();
        assert_eq!(response["id"], "invalid");
        assert_eq!(response["error"]["code"], -32602, "{response}");
        assert!(response.get("result").is_none());
    }
}

#[test]
fn spec_009_r3a_stdio_executes_real_offline_tools() {
    // Real CLI process, no desktop, network, clipboard or persistent user data involved.
    let mut child = Command::new(env!("CARGO_BIN_EXE_aitools"))
        .args(["mcp", "serve"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    for request in [
        json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2025-11-25", "capabilities": {}, "clientInfo": {"name": "fixture", "version": "1"}}}),
        json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
        json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"}),
        json!({"jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": {"name": "text.base64_encode", "arguments": {"input": "你好"}}}),
        json!({"jsonrpc": "2.0", "id": 4, "method": "tools/call", "params": {"name": "text.base64_decode", "arguments": {"input": "***"}}}),
        json!({"jsonrpc": "2.0", "id": 5, "method": "tools/call", "params": {"name": "text.json_format", "arguments": {"input": "[1]"}}}),
    ] {
        writeln!(stdin, "{request}").unwrap();
    }
    drop(stdin);
    let output = child.wait_with_output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let responses: Vec<Value> = String::from_utf8(output.stdout)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(
        responses.len(),
        5,
        "notifications must not receive responses"
    );
    assert_eq!(responses[0]["result"]["protocolVersion"], "2025-11-25");
    assert_eq!(responses[1]["result"]["tools"].as_array().unwrap().len(), 3);
    for tool in responses[1]["result"]["tools"].as_array().unwrap() {
        assert_eq!(tool["inputSchema"]["additionalProperties"], false);
        assert_eq!(tool["inputSchema"]["required"], json!(["input"]));
    }
    assert_eq!(responses[2]["id"], 3);
    assert_eq!(
        responses[2]["result"]["structuredContent"]["output"],
        "5L2g5aW9"
    );
    assert_tool_error(&responses[3], "tool_execution_error");
    assert_eq!(
        responses[4]["result"]["structuredContent"]["output"],
        "[\n  1\n]"
    );
}
