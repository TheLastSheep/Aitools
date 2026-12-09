//! Narrow, truthful stdio execution surface (`SPEC-009-R3a`).
//!
//! Only I/O-free text tools are implemented here. Desktop approvals, external MCP
//! transports and process cancellation are intentionally not bridged by this adapter.

use std::io::{BufRead, BufReader, Write};

use aitools_ai::harness::{canonicalize_json, ErrorObservation};
use aitools_ai::hitl::{GateDecision, PolicyGuard};
use aitools_ai::registry::{RegisteredTool, ToolRegistry, ToolSource};
use aitools_core::RiskTier;
use serde_json::{json, Value};

use crate::Result;

const MAX_INPUT_BYTES: usize = 64 * 1024;
const MAX_OUTPUT_BYTES: usize = 256 * 1024;
const TEXT_TOOLS: [(&str, &str); 3] = [
    ("text.base64_decode", "Decode standard Base64 to UTF-8 text locally; input at most 64 KiB UTF-8"),
    ("text.base64_encode", "Encode UTF-8 text as standard Base64 locally; input at most 64 KiB UTF-8"),
    ("text.json_format", "Format JSON locally, preserving number spelling and duplicate keys; input at most 64 KiB UTF-8, output at most 256 KiB UTF-8"),
];

pub(super) fn builtin_registry() -> ToolRegistry {
    let mut registry = ToolRegistry::new();
    for (name, description) in TEXT_TOOLS {
        registry.register(RegisteredTool {
            name: name.into(),
            plugin_id: None,
            // Reuse the existing built-in tier without exposing any OS I/O executor.
            source: ToolSource::BuiltinOs,
            risk_tier: RiskTier::Tier0ReadOnly,
            description: description.into(),
            input_schema: json!({
                "type": "object",
                "properties": {"input": {"type": "string", "maxLength": MAX_INPUT_BYTES}},
                "required": ["input"],
                "additionalProperties": false
            }),
            skill_markdown: None,
        });
    }
    registry
}

fn is_executable(tool: &RegisteredTool) -> bool {
    tool.source == ToolSource::BuiltinOs
        && tool.plugin_id.is_none()
        && tool.risk_tier == RiskTier::Tier0ReadOnly
        && TEXT_TOOLS.iter().any(|(name, _)| *name == tool.name)
}

fn tool_error(code: &str, message: &str, remediation: &str) -> Value {
    let observation = ErrorObservation {
        error_code: code.into(),
        message: message.into(),
        recoverable: true,
        why_failed: message.into(),
        suggested_fixes: vec![remediation.into()],
        recovery_capability_id: None,
        example_arguments: None,
    };
    let structured = json!(observation);
    json!({
        "isError": true,
        "content": [{"type": "text", "text": structured.to_string()}],
        "structuredContent": structured
    })
}

fn execute(tool: &RegisteredTool, args: &Value) -> Value {
    if !is_executable(tool) {
        return tool_error(
            "unsupported_capability",
            "No local executor is available for this registered tool",
            "Use tools/list to discover the executable stdio subset.",
        );
    }
    let input = args
        .as_object()
        .filter(|args| args.len() == 1)
        .and_then(|args| args.get("input"))
        .and_then(Value::as_str);
    let Some(input) = input else {
        return tool_error(
            "invalid_arguments",
            "Expected exactly one string field: input",
            "Supply {\"input\": \"text\"} without additional fields.",
        );
    };
    if input.len() > MAX_INPUT_BYTES {
        return tool_error(
            "input_too_large",
            "Input exceeds 64 KiB of UTF-8 text",
            "Reduce input before retrying.",
        );
    }
    let output = match tool.name.as_str() {
        "text.json_format" => aitools_toolkit::format_json(input),
        "text.base64_encode" => Ok(aitools_toolkit::base64_encode(input)),
        "text.base64_decode" => aitools_toolkit::base64_decode(input),
        _ => unreachable!("is_executable restricts names to TEXT_TOOLS"),
    };
    match output {
        Ok(output) if output.len() <= MAX_OUTPUT_BYTES => {
            let structured = json!({"output": output});
            json!({
                "isError": false,
                "content": [{"type": "text", "text": structured.to_string()}],
                "structuredContent": structured
            })
        }
        Ok(_) => tool_error(
            "output_too_large",
            "Output exceeds 256 KiB of UTF-8 text",
            "Reduce input size or JSON nesting before retrying.",
        ),
        Err(error) => tool_error(
            "tool_execution_error",
            &error.to_string(),
            "Correct the input JSON or Base64 text before retrying.",
        ),
    }
}

fn invalid_params(id: &Value, message: &str) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32602, "message": message}})
}

/// Handles one MCP request using the executable stdio subset (`SPEC-009-R3a`).
///
/// Notifications produce no response. Caller-provided approval is never trusted;
/// a host policy grant does not create an executor for an unsupported tool.
pub fn handle_mcp_request(
    registry: &ToolRegistry,
    guard: &PolicyGuard,
    req: &Value,
) -> Option<Value> {
    let id = req.get("id")?;
    let method = req.get("method").and_then(Value::as_str).unwrap_or("");
    let params = req.get("params").unwrap_or(&Value::Null);
    let result = match method {
        "initialize" => json!({
            "protocolVersion": "2025-11-25",
            "serverInfo": { "name": "aitools", "version": env!("CARGO_PKG_VERSION") },
            "capabilities": { "tools": {} }
        }),
        "tools/list" => {
            let tools: Vec<Value> = TEXT_TOOLS
                .iter()
                .filter_map(|(name, _)| registry.get(name))
                .filter(|tool| is_executable(tool))
                .map(|tool| {
                    canonicalize_json(&json!({
                        "name": tool.name,
                        "description": tool.description,
                        "inputSchema": tool.input_schema
                    }))
                })
                .collect();
            json!({"tools": tools})
        }
        "tools/call" => {
            let Some(name) = params
                .get("name")
                .and_then(Value::as_str)
                .filter(|name| !name.is_empty())
            else {
                return Some(invalid_params(
                    id,
                    "tools/call requires a non-empty tool name",
                ));
            };
            let args = params
                .get("arguments")
                .cloned()
                .unwrap_or_else(|| json!({}));
            if !args.is_object() {
                return Some(invalid_params(id, "tools/call arguments must be an object"));
            }
            let Some(tool) = registry.get(name) else {
                return Some(invalid_params(id, "Unknown tool name"));
            };
            // Trust lives in the host policy, never in params.approved or tool arguments.
            match guard.evaluate(name, tool.risk_tier, name, &args, false) {
                GateDecision::Allow => execute(tool, &args),
                GateDecision::RequireSessionApproval { .. }
                | GateDecision::RequireExplicitApproval { .. } => tool_error(
                    "confirmation_required",
                    "Host confirmation is required; this stdio adapter has no trusted approval channel",
                    "Use an executable read-only tool from tools/list; caller approval flags cannot authorize execution.",
                ),
            }
        }
        other => {
            return Some(json!({
                "jsonrpc": "2.0", "id": id,
                "error": {"code": -32601, "message": format!("Method not found: {other}")}
            }))
        }
    };
    Some(json!({"jsonrpc": "2.0", "id": id, "result": result}))
}

/// Runs the I/O-free tool catalog over stdio (`SPEC-009-R3a`).
///
/// # Errors
///
/// Returns [`crate::CliError::Io`] or [`crate::CliError::Json`] if reading stdin,
/// parsing JSON-RPC requests, or writing stdout responses fails. Framing limits
/// and recovery from malformed JSON are not implemented by this compatibility adapter.
pub fn serve_mcp_stdio() -> Result<()> {
    let registry = builtin_registry();
    let guard = PolicyGuard::new();
    let stdin = std::io::stdin();
    let mut stdout = std::io::stdout();
    for line in BufReader::new(stdin).lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        let req: Value = serde_json::from_str(&line)?;
        if let Some(resp) = handle_mcp_request(&registry, &guard, &req) {
            writeln!(stdout, "{}", serde_json::to_string(&resp)?)?;
            stdout.flush()?;
        }
    }
    Ok(())
}
