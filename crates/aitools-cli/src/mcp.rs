//! Narrow, truthful stdio execution surface (`SPEC-009-R3a`).
//!
//! Only I/O-free text tools are implemented here. Desktop approvals, external MCP
//! transports and process cancellation are intentionally not bridged by this adapter.

use std::io::{BufRead, BufReader, Write};

use aitools_ai::harness::{canonicalize_json, ErrorObservation};
use aitools_ai::hitl::{GateDecision, PolicyGuard};
use aitools_ai::registry::{RegisteredTool, ToolRegistry, ToolSource};
use aitools_core::RiskTier;
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use crate::{CliError, Result};

pub const MAX_INPUT_BYTES: usize = 64 * 1024;
pub const MAX_OUTPUT_BYTES: usize = 256 * 1024;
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

/// Upper bound on the entries one `tools/list` answer may carry (`SPEC-009-R3e`).
///
/// The bound is a size guard only. Whether a page still fits [`MAX_FRAME_BYTES`] is decided by the
/// frame writer, not here.
pub const MAX_TOOLS_PER_PAGE: usize = 64;

/// Cache hint published on a modern-era `tools/list` result (`SPEC-009-R3e`). Five minutes matches
/// how long a host may reuse a catalog before re-discovering it, and stays well under the
/// one-hour `server/discover` hint.
const TOOLS_TTL_MS: u64 = 300_000;

/// Result `_meta` key carrying the catalog identity. `io.modelcontextprotocol/*` is reserved by the
/// specification, so the adapter publishes its own namespace.
const META_CATALOG_FINGERPRINT: &str = "io.aitools/catalogFingerprint";

/// Hex characters published per digest, which is also the digest prefix a cursor carries.
const DIGEST_PREFIX_HEX: usize = 16;

/// Decoded cursor length: `u32` little-endian offset followed by 8 fingerprint bytes.
const CURSOR_BYTES: usize = 12;

/// Lowercase hex SHA-256 over `bytes`.
fn digest_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hasher
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// The leading [`DIGEST_PREFIX_HEX`] characters of a digest, as raw bytes.
fn digest_prefix_bytes(fingerprint: &str) -> [u8; 8] {
    let mut prefix = [0u8; 8];
    for (index, slot) in prefix.iter_mut().enumerate() {
        *slot = u8::from_str_radix(&fingerprint[index * 2..index * 2 + 2], 16)
            .expect("digest_hex output is lowercase hex");
    }
    prefix
}

/// The tag half of a `tool_id`. Every source the adapter can list is named here; an unmapped source
/// yields no entry instead of being served under a borrowed tag.
fn source_tag(source: ToolSource) -> Option<&'static str> {
    match source {
        ToolSource::BuiltinOs => Some("builtin-os"),
        ToolSource::NativeV2Plugin => Some("native-v2"),
        ToolSource::RustWasmWit => Some("rust-wasm"),
        ToolSource::LegacyZToolsSynthesized => Some("legacy-ztools"),
        ToolSource::ExternalMcp => Some("external-mcp"),
    }
}

/// One executable catalog row: the wire descriptor plus the identity the pagination contract keys on.
#[derive(Debug, Clone)]
pub(crate) struct CatalogEntry {
    /// `source_tag + '\u{0}' + name`, the lexicographic sort key.
    tool_id: String,
    /// First 16 hex characters of SHA-256 over the canonical descriptor.
    descriptor_version: String,
    /// The descriptor exactly as it is written to the client.
    descriptor: Value,
}

impl CatalogEntry {
    /// Derives an entry from a registered tool, canonicalizing the descriptor before hashing it so a
    /// caller cannot smuggle in key order.
    pub(crate) fn new(tool: &RegisteredTool) -> Option<Self> {
        let tag = source_tag(tool.source)?;
        let descriptor = canonicalize_json(&json!({
            "description": tool.description,
            "inputSchema": tool.input_schema,
            "name": tool.name,
        }));
        Some(Self {
            tool_id: format!("{tag}\u{0}{}", tool.name),
            descriptor_version: digest_hex(descriptor.to_string().as_bytes())[..DIGEST_PREFIX_HEX]
                .to_string(),
            descriptor,
        })
    }
}

/// The full executable catalog and the identity every cursor is bound to.
#[derive(Debug, Clone)]
pub(crate) struct Catalog {
    entries: Vec<CatalogEntry>,
    fingerprint: String,
    fingerprint_prefix: [u8; 8],
}

impl Catalog {
    /// Orders entries by `tool_id` and derives `catalog_fingerprint` from the ordered
    /// `tool_id + ':' + descriptor_version` lines. Input order is irrelevant by construction.
    pub(crate) fn from_entries(mut entries: Vec<CatalogEntry>) -> Self {
        entries.sort_by(|left, right| left.tool_id.cmp(&right.tool_id));
        let lines: Vec<String> = entries
            .iter()
            .map(|entry| format!("{}:{}", entry.tool_id, entry.descriptor_version))
            .collect();
        let fingerprint = digest_hex(lines.join("\n").as_bytes())[..DIGEST_PREFIX_HEX].to_string();
        let fingerprint_prefix = digest_prefix_bytes(&fingerprint);
        Self {
            entries,
            fingerprint,
            fingerprint_prefix,
        }
    }

    /// Builds the catalog the wire serves: the executable registered tools, keyed by identity.
    ///
    /// Membership comes from the `TEXT_TOOLS` allowlist (the registry exposes no enumeration); the
    /// emitted order never does, because `from_entries` sorts on `tool_id`.
    fn from_registry(registry: &ToolRegistry) -> Self {
        Self::from_entries(
            TEXT_TOOLS
                .iter()
                .filter_map(|(name, _)| registry.get(name))
                .filter(|tool| is_executable(tool))
                .filter_map(CatalogEntry::new)
                .collect(),
        )
    }

    fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

/// One served page plus the cursor that reaches the following page, if a following page exists.
#[derive(Debug)]
pub(crate) struct CatalogPage {
    tools: Vec<Value>,
    next_cursor: Option<String>,
}

/// Why a `params.cursor` value cannot be served (`SPEC-009-R3e`). Each variant needs different client
/// behaviour, so they are never collapsed into one reason.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CursorRejection {
    /// Present, but not a string, empty, not base64url, or not 12 bytes.
    Invalid,
    /// Well formed, but bound to a different catalog identity.
    Stale,
    /// Bound to this catalog, but positioned past its last entry.
    OutOfRange,
}

impl CursorRejection {
    pub(crate) fn reason(self) -> &'static str {
        match self {
            CursorRejection::Invalid => "invalid_cursor",
            CursorRejection::Stale => "stale_cursor",
            CursorRejection::OutOfRange => "out_of_range_cursor",
        }
    }

    pub(crate) fn message(self) -> &'static str {
        match self {
            CursorRejection::Invalid => {
                "params.cursor must be base64url over a 4-byte little-endian offset and 8 fingerprint bytes"
            }
            CursorRejection::Stale => {
                "the cursor was issued for a different catalog fingerprint; restart from an uncursored tools/list"
            }
            CursorRejection::OutOfRange => {
                "the cursor points past the last catalog entry; the catalog changed or the cursor was not server-issued"
            }
        }
    }
}

/// Encodes the cursor shape the clause pins: offset then fingerprint prefix, base6url unpadded.
fn encode_cursor(offset: u32, fingerprint_prefix: [u8; 8]) -> String {
    let mut bytes = Vec::with_capacity(CURSOR_BYTES);
    bytes.extend_from_slice(&offset.to_le_bytes());
    bytes.extend_from_slice(&fingerprint_prefix);
    URL_SAFE_NO_PAD.encode(bytes)
}

/// Decodes a cursor and checks it against the live catalog identity.
fn decode_cursor(
    cursor: &str,
    fingerprint_prefix: [u8; 8],
) -> std::result::Result<u32, CursorRejection> {
    let bytes = URL_SAFE_NO_PAD
        .decode(cursor)
        .map_err(|_| CursorRejection::Invalid)?;
    if bytes.len() != CURSOR_BYTES {
        return Err(CursorRejection::Invalid);
    }
    if bytes[4..] != fingerprint_prefix {
        return Err(CursorRejection::Stale);
    }
    let mut offset = [0u8; 4];
    offset.copy_from_slice(&bytes[..4]);
    Ok(u32::from_le_bytes(offset))
}

/// Serves `params.cursor` against `catalog`. `Value::Null` covers both an absent and an explicit null
/// cursor, which the clause defines as the first page.
///
/// @example let page = page_catalog(&catalog, &Value::Null, MAX_TOOLS_PER_PAGE).unwrap();
pub(crate) fn page_catalog(
    catalog: &Catalog,
    cursor: &Value,
    page_size: usize,
) -> std::result::Result<CatalogPage, CursorRejection> {
    let offset = match cursor {
        Value::String(text) => {
            let requested = decode_cursor(text, catalog.fingerprint_prefix)?;
            usize::try_from(requested).unwrap_or(usize::MAX)
        }
        Value::Null => 0,
        _ => return Err(CursorRejection::Invalid),
    };
    if catalog.is_empty() || offset >= catalog.entries.len() {
        return Err(CursorRejection::OutOfRange);
    }
    let end = offset
        .saturating_add(page_size.max(1))
        .min(catalog.entries.len());
    let tools = catalog.entries[offset..end]
        .iter()
        .map(|entry| entry.descriptor.clone())
        .collect();
    // A Vec's length always fits `u32` on the platforms this CLI ships, so the end index is a valid
    // next-page offset rather than a silently clamped one.
    let next_cursor = (end < catalog.entries.len())
        .then(|| encode_cursor(end as u32, catalog.fingerprint_prefix));
    Ok(CatalogPage { tools, next_cursor })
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

/// Byte budget for one serialized protocol frame in either direction (`SPEC-009-R3b`).
///
/// This is the transport cap. It is deliberately separate from [`MAX_INPUT_BYTES`]
/// (tool input text) and [`MAX_OUTPUT_BYTES`] (tool result text).
pub const MAX_FRAME_BYTES: usize = 1024 * 1024;

/// Protocol versions this adapter speaks, newest first (`SPEC-009-R3b`).
pub const SUPPORTED_PROTOCOL_VERSIONS: [&str; 2] = ["2026-07-28", "2025-11-25"];

/// Outcome of reading one newline-delimited stdio frame.
#[derive(Debug)]
pub enum FrameRead {
    /// Nothing left to read.
    Eof,
    /// One complete message without its delimiter.
    Frame(String),
    /// End of input reached while a message was still open.
    Truncated(String),
    /// Bytes that did not decode as UTF-8; reported instead of lossily repaired.
    InvalidUtf8 {
        /// Bytes consumed before the decode failure.
        bytes: usize,
    },
    /// A single message exceeded [`MAX_FRAME_BYTES`]; it was discarded.
    Oversized {
        /// The cap that was exceeded.
        limit: usize,
        /// Bytes consumed and dropped for that message.
        discarded_bytes: usize,
    },
}

/// Standard JSON-RPC codes used by the framing boundary (`SPEC-009-R3b`).
const PARSE_ERROR: i64 = -32700;
const INVALID_REQUEST: i64 = -32600;
const METHOD_NOT_FOUND: i64 = -32601;
const INVALID_PARAMS: i64 = -32602;
const INTERNAL_ERROR: i64 = -32603;
/// MCP 2026-07-28 assigns `UnsupportedProtocolVersion` inside the reserved sub-range.
const UNSUPPORTED_PROTOCOL_VERSION: i64 = -32022;

const META_VERSION: &str = "io.modelcontextprotocol/protocolVersion";
const META_CAPABILITIES: &str = "io.modelcontextprotocol/clientCapabilities";
const META_SERVER_INFO: &str = "io.modelcontextprotocol/serverInfo";
const MODERN_VERSION: &str = "2026-07-28";
const LEGACY_VERSION: &str = "2025-11-25";
/// Cache hint for `server/discover`; the catalog is builtin and process-local.
const DISCOVER_TTL_MS: u64 = 3_600_000;

fn error_frame(id: Value, code: i64, message: &str, data: Value) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message, "data": data}})
}

fn invalid_request(id: Value, reason: &str, detail: &str) -> Value {
    error_frame(id, INVALID_REQUEST, detail, json!({"reason": reason}))
}

fn invalid_params_with_reason(id: &Value, reason: &str, detail: &str) -> Value {
    error_frame(
        id.clone(),
        INVALID_PARAMS,
        detail,
        json!({"reason": reason}),
    )
}

fn method_not_found(id: &Value, method: &str) -> Value {
    error_frame(
        id.clone(),
        METHOD_NOT_FOUND,
        &format!("Method not found: {method}"),
        json!({"reason": "unknown_method"}),
    )
}

fn unsupported_version(id: &Value, requested: &str) -> Value {
    error_frame(
        id.clone(),
        UNSUPPORTED_PROTOCOL_VERSION,
        "Unsupported protocol version",
        json!({"supported": SUPPORTED_PROTOCOL_VERSIONS, "requested": requested}),
    )
}

fn parse_error(reason: &str, detail: &str, data: Value) -> Value {
    let mut frame = error_frame(Value::Null, PARSE_ERROR, detail, json!({"reason": reason}));
    if let Some(object) = data.as_object() {
        if let Some(target) = frame["error"]["data"].as_object_mut() {
            for (key, value) in object {
                target.insert(key.clone(), value.clone());
            }
        }
    }
    frame
}

fn server_info() -> Value {
    json!({"name": "aitools", "version": env!("CARGO_PKG_VERSION")})
}

/// A validated JSON-RPC request or notification frame.
struct Request<'a> {
    id: Value,
    is_notification: bool,
    method: String,
    params: &'a Value,
}

impl Request<'_> {
    /// Errors are only ever answerable to a request; a notification stays silent.
    fn reject(&self, frame: Value) -> Option<Value> {
        (!self.is_notification).then_some(frame)
    }
}

/// Handles one MCP request using the executable stdio subset (`SPEC-009-R3a`).
///
/// Envelope validation comes first: a frame that is not a single well-typed
/// JSON-RPC request answers `-32600` (with a null id when the id is unusable)
/// rather than being dispatched or dropped. `params._meta` decides the protocol
/// era: carrying either per-request metadata key selects the 2026-07-28 rules,
/// while a `_meta` that holds neither (for example only `progressToken`) stays
/// on the legacy `2025-11-25` handshake path (`SPEC-009-R3b`).
///
/// Notifications produce no response. Caller-provided approval is never trusted;
/// a host policy grant does not create an executor for an unsupported tool.
pub fn handle_mcp_request(
    registry: &ToolRegistry,
    guard: &PolicyGuard,
    req: &Value,
) -> Option<Value> {
    let Some(object) = req.as_object() else {
        return Some(invalid_request(
            Value::Null,
            "message_must_be_an_object",
            "an MCP frame must be one JSON-RPC request object; batch arrays are not supported",
        ));
    };
    let raw_id = object.get("id");
    let id = match raw_id {
        None => Value::Null,
        Some(Value::String(text)) if !text.is_empty() => Value::String(text.clone()),
        Some(value @ Value::Number(_)) if value.as_i64().is_some() || value.as_u64().is_some() => {
            value.clone()
        }
        Some(_) => {
            return Some(invalid_request(
                Value::Null,
                "id_must_be_a_string_or_integer",
                "the request id is unusable, so it is not echoed",
            ))
        }
    };
    if !matches!(object.get("jsonrpc"), Some(Value::String(version)) if version == "2.0") {
        return Some(invalid_request(
            id,
            "jsonrpc_must_be_2_0",
            "the jsonrpc member must be the string \"2.0\"",
        ));
    }
    let method = match object.get("method") {
        Some(Value::String(text)) if !text.is_empty() => text.clone(),
        _ => {
            return Some(invalid_request(
                id,
                "method_must_be_a_non_empty_string",
                "the method member is missing or not a non-empty string",
            ))
        }
    };
    let owned_null = Value::Null;
    let params = match object.get("params") {
        None | Some(Value::Null) => &owned_null,
        Some(Value::Object(_)) => object.get("params").unwrap_or(&owned_null),
        _ => {
            return Some(invalid_request(
                id,
                "params_must_be_an_object",
                "the params member must be an object when present",
            ))
        }
    };
    let request = Request {
        id,
        is_notification: raw_id.is_none(),
        method,
        params,
    };

    if let Some(meta) = params.get("_meta") {
        if !meta.is_object() {
            return request.reject(invalid_params_with_reason(
                &request.id,
                "_meta_must_be_object",
                "params._meta must be an object when present",
            ));
        }
    }
    let meta = params.get("_meta").and_then(Value::as_object);
    let announces_modern_metadata = meta.is_some_and(|meta| {
        meta.contains_key(META_VERSION) || meta.contains_key(META_CAPABILITIES)
    });
    let mut era = Era::Legacy;
    if announces_modern_metadata {
        let announced = meta
            .and_then(|meta| meta.get(META_VERSION))
            .and_then(Value::as_str);
        if announced.is_none() {
            return request.reject(invalid_params_with_reason(
                &request.id,
                META_VERSION,
                "a per-request _meta must carry io.modelcontextprotocol/protocolVersion as a string",
            ));
        }
        if !meta
            .and_then(|meta| meta.get(META_CAPABILITIES))
            .is_some_and(Value::is_object)
        {
            return request.reject(invalid_params_with_reason(
                &request.id,
                META_CAPABILITIES,
                "a per-request _meta must carry io.modelcontextprotocol/clientCapabilities as an object",
            ));
        }
        let Some(announced) = announced else {
            return request.reject(invalid_params_with_reason(
                &request.id,
                META_VERSION,
                "a per-request _meta must carry io.modelcontextprotocol/protocolVersion as a string",
            ));
        };
        if !SUPPORTED_PROTOCOL_VERSIONS.contains(&announced) {
            return request.reject(unsupported_version(&request.id, announced));
        }
        if announced == MODERN_VERSION {
            era = Era::Modern;
        }
    }
    if request.is_notification {
        return None;
    }
    let id = request.id.clone();
    let params = request.params;

    let mut result = match request.method.as_str() {
        "server/discover" if era == Era::Modern => json!({
            "resultType": "complete",
            "supportedVersions": SUPPORTED_PROTOCOL_VERSIONS,
            "capabilities": {"tools": {}},
            "ttlMs": DISCOVER_TTL_MS,
            "cacheScope": "public",
        }),
        "initialize" if era == Era::Modern => {
            return Some(error_frame(
                id,
                METHOD_NOT_FOUND,
                "initialize was removed in 2026-07-28; call server/discover and send the version in params._meta",
                json!({"reason": "handshake_removed"}),
            ))
        }
        "initialize" => {
            for key in ["protocolVersion", "capabilities", "clientInfo"] {
                let present = match key {
                    "protocolVersion" => params.get(key).and_then(Value::as_str).is_some(),
                    _ => params.get(key).is_some_and(Value::is_object),
                };
                if !present {
                    return Some(invalid_params_with_reason(
                        &id,
                        key,
                        "initialize requires protocolVersion, capabilities and clientInfo",
                    ));
                }
            }
            // The handshake path implements the 2025-11-25 lifecycle, so a request for
            // any other version is answered with a substitute rather than an echo.
            json!({
                "protocolVersion": LEGACY_VERSION,
                "capabilities": {"tools": {}},
                "serverInfo": server_info(),
            })
        }
        "tools/list" => {
            let catalog = Catalog::from_registry(registry);
            let cursor = params
                .get("cursor")
                .cloned()
                .unwrap_or(Value::Null);
            let page = match page_catalog(&catalog, &cursor, MAX_TOOLS_PER_PAGE) {
                Ok(page) => page,
                Err(rejection) => {
                    return Some(invalid_params_with_reason(
                        &id,
                        rejection.reason(),
                        rejection.message(),
                    ))
                }
            };
            let mut result = json!({"tools": page.tools});
            if let Some(next_cursor) = page.next_cursor {
                result["nextCursor"] = json!(next_cursor);
            }
            if era == Era::Modern {
                // A 2026-07-28 result is a paginated, cacheable one; the legacy shape above is not.
                result["resultType"] = json!("complete");
                result["ttlMs"] = json!(TOOLS_TTL_MS);
                result["cacheScope"] = json!("public");
                result["_meta"] = json!({META_CATALOG_FINGERPRINT: catalog.fingerprint});
            }
            result
        }
        "tools/call" => {
            let Some(name) = params
                .get("name")
                .and_then(Value::as_str)
                .filter(|name| !name.is_empty())
            else {
                return Some(invalid_params(&id, "tools/call requires a non-empty tool name"));
            };
            let args = params
                .get("arguments")
                .cloned()
                .unwrap_or_else(|| json!({}));
            if !args.is_object() {
                return Some(invalid_params(&id, "tools/call arguments must be an object"));
            }
            let Some(tool) = registry.get(name) else {
                return Some(invalid_params(&id, "Unknown tool name"));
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
        "ping" => json!({}),
        other => return Some(method_not_found(&id, other)),
    };
    if era == Era::Modern {
        if let Some(object) = result.as_object_mut() {
            // `tools/list` may already carry the catalog identity in `_meta`; merge rather than
            // replace, or one of the two keys disappears from the answer.
            let mut meta = match object.remove("_meta") {
                Some(Value::Object(existing)) => existing,
                _ => serde_json::Map::new(),
            };
            meta.insert(META_SERVER_INFO.to_string(), json!(server_info()));
            object.insert("_meta".to_string(), Value::Object(meta));
        }
    }
    Some(json!({"jsonrpc": "2.0", "id": id, "result": result}))
}

/// The protocol era a request is speaking (`SPEC-009-R3b`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Era {
    /// 2025-11-25: `initialize` handshake, no per-request metadata required.
    Legacy,
    /// 2026-07-28: stateless per-request `_meta`, `server/discover` instead of a handshake.
    Modern,
}

/// Reads one newline-delimited stdio frame without buffering past [`MAX_FRAME_BYTES`].
///
/// Bytes beyond the cap are consumed and dropped until the next delimiter, so one
/// hostile line cannot grow the process, and the caller still sees the following
/// message. Invalid UTF-8 is reported instead of being repaired by lossy decoding.
///
/// # Errors
///
/// Propagates the underlying [`std::io::Error`] from the reader.
pub fn read_bounded_frame<R: BufRead>(reader: &mut R) -> std::io::Result<FrameRead> {
    let mut buffer: Vec<u8> = Vec::new();
    let mut seen = 0_usize;
    let mut oversized = false;
    let mut terminated = false;

    while !oversized {
        let filled = reader.fill_buf()?;
        if filled.is_empty() {
            break;
        }
        match filled.iter().position(|byte| *byte == b'\n') {
            Some(index) => {
                // The delimiter can arrive in the chunk that crosses the cap, so the
                // budget is measured against the whole message, not only buffered chunks.
                oversized = seen + index > MAX_FRAME_BYTES;
                seen += index + 1;
                terminated = true;
                if oversized {
                    buffer.clear();
                } else {
                    buffer.extend_from_slice(&filled[..index]);
                }
                reader.consume(index + 1);
                break;
            }
            None => {
                let taken = filled.len();
                seen += taken;
                oversized = seen > MAX_FRAME_BYTES;
                if oversized {
                    buffer.clear();
                } else {
                    buffer.extend_from_slice(filled);
                }
                reader.consume(taken);
            }
        }
    }
    if oversized {
        // Drop only what is left of that message. When the terminating chunk itself
        // crossed the cap the delimiter is already consumed, so nothing further is read.
        let mut discarded = seen;
        while !terminated {
            let filled = reader.fill_buf()?;
            if filled.is_empty() {
                break;
            }
            match filled.iter().position(|byte| *byte == b'\n') {
                Some(index) => {
                    discarded += index + 1;
                    reader.consume(index + 1);
                    terminated = true;
                }
                None => {
                    let taken = filled.len();
                    discarded += taken;
                    reader.consume(taken);
                }
            }
        }
        return Ok(FrameRead::Oversized {
            limit: MAX_FRAME_BYTES,
            discarded_bytes: discarded,
        });
    }
    if seen == 0 {
        return Ok(FrameRead::Eof);
    }
    let mut frame = match String::from_utf8(buffer) {
        Ok(text) => text,
        Err(_) => return Ok(FrameRead::InvalidUtf8 { bytes: seen }),
    };
    if frame.ends_with('\r') {
        frame.pop();
    }
    Ok(if terminated {
        FrameRead::Frame(frame)
    } else {
        FrameRead::Truncated(frame)
    })
}

/// Serializes one response frame, replacing an over-budget payload with a bounded error.
fn bounded_frame(response: &Value) -> crate::Result<String> {
    match serde_json::to_string(response) {
        Ok(text) if text.len() <= MAX_FRAME_BYTES => Ok(text),
        Ok(_) | Err(_) => {
            let fallback = error_frame(
                Value::Null,
                INTERNAL_ERROR,
                "The response exceeds the transport frame budget",
                json!({"reason": "response_frame_too_large", "limitBytes": MAX_FRAME_BYTES}),
            );
            serde_json::to_string(&fallback).map_err(CliError::from)
        }
    }
}

/// Runs one bounded stdio MCP session over the given frame source and sink.
///
/// A malformed, oversized, undecodable or truncated frame answers with exactly one
/// protocol error and the session continues; only a real stream failure or EOF ends it.
///
/// # Errors
///
/// Returns [`CliError::Io`] when the reader fails mid-stream or the writer cannot
/// accept a frame, and [`CliError::Json`] if a response cannot be serialized at all.
pub fn serve_mcp_frames<R: BufRead, W: Write>(reader: &mut R, writer: &mut W) -> Result<()> {
    let registry = builtin_registry();
    let guard = PolicyGuard::new();
    loop {
        match read_bounded_frame(reader)? {
            FrameRead::Eof => return Ok(()),
            FrameRead::Oversized {
                limit,
                discarded_bytes,
            } => {
                write_frame(
                    writer,
                    &parse_error(
                        "frame_too_large",
                        "The message exceeds the frame budget and was discarded",
                        json!({"limitBytes": limit, "discardedBytes": discarded_bytes}),
                    ),
                )?;
            }
            FrameRead::InvalidUtf8 { bytes } => {
                write_frame(
                    writer,
                    &parse_error(
                        "invalid_utf8",
                        "The message is not valid UTF-8",
                        json!({"byteCount": bytes}),
                    ),
                )?;
            }
            FrameRead::Truncated(frame) => {
                if !frame.trim().is_empty() {
                    write_frame(
                        writer,
                        &parse_error(
                            "unterminated_frame",
                            "The stream ended before the message was newline terminated",
                            json!({"byteCount": frame.len()}),
                        ),
                    )?;
                }
                return Ok(());
            }
            FrameRead::Frame(frame) => {
                if frame.trim().is_empty() {
                    continue;
                }
                let req: Value = match serde_json::from_str(&frame) {
                    Ok(value) => value,
                    Err(error) => {
                        let detail: String = error
                            .to_string()
                            .chars()
                            .map(|ch| if ch == '\n' { ' ' } else { ch })
                            .collect();
                        write_frame(writer, &parse_error("invalid_json", &detail, Value::Null))?;
                        continue;
                    }
                };
                if let Some(response) = handle_mcp_request(&registry, &guard, &req) {
                    write_frame(writer, &response)?;
                }
            }
        }
    }
}

/// Writes one complete newline-terminated frame and flushes it to the peer.
fn write_frame<W: Write>(writer: &mut W, response: &Value) -> Result<()> {
    writeln!(writer, "{}", bounded_frame(response)?)?;
    writer.flush()?;
    Ok(())
}

/// Runs the stdio MCP adapter over the process streams (`SPEC-009-R3a`, `SPEC-009-R3b`).
///
/// # Errors
///
/// Returns [`CliError::Io`] if reading stdin or writing stdout fails. A malformed
/// frame is answered with a JSON-RPC parse error and the session continues.
pub fn serve_mcp_stdio() -> Result<()> {
    let stdin = std::io::stdin();
    let mut stdout = std::io::stdout();
    serve_mcp_frames(&mut BufReader::new(stdin), &mut stdout)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    /// A sink that accepts a fixed byte budget and then behaves like a closed stdout.
    struct FailingSink {
        allowed: usize,
        written: Vec<u8>,
    }

    impl Write for FailingSink {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            if self.written.len() + buf.len() > self.allowed {
                return Err(std::io::Error::other("stdout is gone"));
            }
            self.written.extend_from_slice(buf);
            Ok(buf.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn spec_009_r3b_an_unwritable_stdout_ends_the_session_with_an_error() {
        let source = concat!(
            "{\"jsonrpc\": \"2.0\", \"id\": 1, \"method\": \"ping\"}\n",
            "{\"jsonrpc\": \"2.0\", \"id\": 2, \"method\": \"ping\"}\n",
        );
        let mut reader = BufReader::new(Cursor::new(source.as_bytes().to_vec()));
        // Room for exactly the first frame; the second write must surface as an error
        // rather than being treated like another recoverable bad input.
        let mut sink = FailingSink {
            allowed: 37,
            written: Vec::new(),
        };
        let outcome = serve_mcp_frames(&mut reader, &mut sink);
        match outcome {
            Err(CliError::Io(error)) => assert_eq!(error.to_string(), "stdout is gone"),
            other => panic!("an unwritable stdout must end the session, got {other:?}"),
        }
        assert_eq!(
            String::from_utf8_lossy(&sink.written).matches('\n').count(),
            1,
            "only the frame that fit stays on the wire: {}",
            String::from_utf8_lossy(&sink.written)
        );
    }

    #[test]
    fn spec_009_r3b_replaces_an_oversized_response_frame_with_a_bounded_error() {
        let bloated =
            json!({"jsonrpc": "2.0", "id": 1, "result": {"blob": "x".repeat(MAX_FRAME_BYTES + 1)}});
        let frame = bounded_frame(&bloated).expect("the fallback frame is always serializable");
        assert!(
            frame.len() <= MAX_FRAME_BYTES,
            "a guard must not itself overflow"
        );
        assert!(
            frame.len() < 512,
            "the fallback stays small, got {}",
            frame.len()
        );
        let parsed: Value = serde_json::from_str(&frame).expect("fallback parses");
        assert_eq!(parsed["error"]["code"], INTERNAL_ERROR);
        assert_eq!(
            parsed["error"]["data"]["reason"],
            "response_frame_too_large"
        );
        assert_eq!(
            parsed["error"]["data"]["limitBytes"],
            MAX_FRAME_BYTES as u64
        );
        assert!(!frame.contains('\n'));

        let small =
            bounded_frame(&json!({"jsonrpc": "2.0", "id": 2, "result": {}})).expect("serializes");
        assert_eq!(small, r#"{"id":2,"jsonrpc":"2.0","result":{}}"#);
    }

    #[test]
    fn spec_009_r3b_protocol_errors_never_adopt_a_reserved_legacy_code() {
        for frame in [
            parse_error("invalid_json", "bad", Value::Null),
            invalid_request(Value::Null, "reason", "detail"),
            method_not_found(&json!(1), "m"),
            unsupported_version(&json!(1), "1900-01-01"),
            invalid_params_with_reason(&json!(1), "reason", "detail"),
        ] {
            let code = frame["error"]["code"].as_i64().expect("numeric code");
            assert_ne!(code, -32002, "{frame}");
            assert_ne!(code, -32042, "{frame}");
            assert!(
                [
                    PARSE_ERROR,
                    INVALID_REQUEST,
                    METHOD_NOT_FOUND,
                    INVALID_PARAMS,
                    UNSUPPORTED_PROTOCOL_VERSION
                ]
                .contains(&code),
                "{frame}"
            );
        }
        assert_eq!(
            unsupported_version(&json!(1), "1900-01-01")["error"]["data"]["supported"],
            json!(SUPPORTED_PROTOCOL_VERSIONS)
        );
    }

    /// A registered tool with a caller-chosen description, so a synthetic catalog can vary identity
    /// and descriptor text independently.
    fn synthetic_tool(name: &str, description: &str, source: ToolSource) -> RegisteredTool {
        RegisteredTool {
            name: name.into(),
            plugin_id: None,
            source,
            risk_tier: RiskTier::Tier0ReadOnly,
            description: description.into(),
            input_schema: json!({"type": "object"}),
            skill_markdown: None,
        }
    }

    /// The three-entry mixed-source catalog used by the identity cases. Hand-worked digests below come
    /// from `python3` (`hashlib` + `json.dumps(separators=(',',':'), sort_keys=True)`) over the
    /// canonical descriptor, not from this module.
    fn mixed_catalog() -> Catalog {
        Catalog::from_entries(
            [
                ("native-v2", "text.base64_decode", "d-other"),
                ("builtin-os", "text.base64_decode", "d-dup"),
                ("builtin-os", "a", "d-a"),
            ]
            .iter()
            .filter_map(|(tag, name, description)| {
                let source = match *tag {
                    "builtin-os" => ToolSource::BuiltinOs,
                    _ => ToolSource::NativeV2Plugin,
                };
                CatalogEntry::new(&synthetic_tool(name, description, source))
            })
            .collect(),
        )
    }

    /// A catalog of `count` entries whose names sort predictably (`tool-0000`..).
    fn large_catalog(count: usize) -> Catalog {
        Catalog::from_entries(
            (0..count)
                .filter_map(|index| {
                    CatalogEntry::new(&synthetic_tool(
                        &format!("tool-{index:04}"),
                        &format!("description {index}"),
                        ToolSource::BuiltinOs,
                    ))
                })
                .collect(),
        )
    }

    fn page_names(page: &CatalogPage) -> Vec<String> {
        page.tools
            .iter()
            .map(|tool| tool["name"].as_str().expect("named descriptor").to_string())
            .collect()
    }

    /// Builds the documented cursor frame with the base64 crate directly, so the paging code's own
    /// encoder is never used to produce the expectation.
    fn cursor_at(offset: u32, catalog: &Catalog) -> String {
        let mut bytes = offset.to_le_bytes().to_vec();
        bytes.extend_from_slice(&catalog.fingerprint_prefix);
        URL_SAFE_NO_PAD.encode(bytes)
    }

    #[test]
    fn spec_009_r3e_orders_the_catalog_by_tool_id_and_pins_descriptor_versions() {
        let catalog = mixed_catalog();
        let ids: Vec<&str> = catalog
            .entries
            .iter()
            .map(|entry| entry.tool_id.as_str())
            .collect();
        // Source tag first, then name: the two `text.base64_decode` tools stay separate and the
        // insertion order (native-v2 first) is not what the caller sees.
        assert_eq!(
            ids,
            vec![
                "builtin-os\u{0}a",
                "builtin-os\u{0}text.base64_decode",
                "native-v2\u{0}text.base64_decode"
            ],
            "identity order is source tag then name, never insertion order: {ids:?}"
        );
        let versions: Vec<&str> = catalog
            .entries
            .iter()
            .map(|entry| entry.descriptor_version.as_str())
            .collect();
        assert_eq!(
            versions,
            vec!["46a1e63d3b0879ce", "46abceababc6e34f", "d2441155e861c85c"],
            "descriptor versions are independent derivation over the canonical descriptor: {versions:?}"
        );
        assert_eq!(
            catalog.fingerprint, "0875a910a3f15be0",
            "the aggregate identity must match the independent derivation"
        );
        // Same name in two sources cannot collapse into one entry.
        assert_ne!(versions[1], versions[2]);
        // Descriptor text is part of the identity, so a rename is not invisible.
        let renamed = Catalog::from_entries(vec![CatalogEntry::new(&synthetic_tool(
            "a",
            "d-a-changed",
            ToolSource::BuiltinOs,
        ))
        .expect("entry")]);
        assert_ne!(renamed.entries[0].descriptor_version, "46a1e63d3b0879ce");
    }

    #[test]
    fn spec_009_r3e_pages_a_large_catalog_without_loss_or_repetition() {
        let catalog = large_catalog(130);
        assert_eq!(MAX_TOOLS_PER_PAGE, 64, "the clause pins the page bound");
        let mut seen: Vec<String> = Vec::new();
        let mut cursor = Value::Null;
        let mut pages = 0usize;
        loop {
            let page =
                page_catalog(&catalog, &cursor, MAX_TOOLS_PER_PAGE).unwrap_or_else(|rejection| {
                    panic!("page {pages} rejected with {:?}", rejection.reason())
                });
            assert!(
                page.tools.len() <= MAX_TOOLS_PER_PAGE,
                "page bound exceeded"
            );
            seen.extend(page_names(&page));
            pages += 1;
            match page.next_cursor {
                Some(next) => cursor = json!(next),
                None => break,
            }
            assert!(pages < 10, "traversal must terminate, got {pages} pages");
        }
        assert_eq!(pages, 3, "130 entries at 64 per page is 64 + 64 + 2");
        assert_eq!(seen.len(), 130, "no entry lost or duplicated across pages");
        assert_eq!(
            seen,
            (0..130)
                .map(|index| format!("tool-{index:04}"))
                .collect::<Vec<String>>(),
            "pages must follow the identity order exactly once"
        );
    }

    #[test]
    fn spec_009_r3e_a_server_issued_cursor_replays_to_the_next_page() {
        let catalog = large_catalog(130);
        let first = page_catalog(&catalog, &Value::Null, MAX_TOOLS_PER_PAGE).expect("first page");
        let next = first
            .next_cursor
            .clone()
            .expect("more entries follow page one");
        let second =
            page_catalog(&catalog, &json!(next), MAX_TOOLS_PER_PAGE).unwrap_or_else(|rejection| {
                panic!(
                    "a server-issued cursor must be accepted: {}",
                    rejection.reason()
                )
            });
        assert_eq!(
            page_names(&second).first().map(String::as_str),
            Some("tool-0064")
        );
        assert_eq!(second.tools.len(), 64);
        assert!(
            second.next_cursor.is_some(),
            "entries remain after page two"
        );

        // And the last page carries no cursor member at all, so a client loop stops.
        let third = page_catalog(
            &catalog,
            &json!(second.next_cursor.unwrap()),
            MAX_TOOLS_PER_PAGE,
        )
        .expect("third page");
        assert_eq!(third.tools.len(), 2);
        assert!(
            third.next_cursor.is_none(),
            "the final page must not advertise a cursor"
        );

        // The three-tool catalog never issues a cursor in the first place.
        let small = mixed_catalog();
        let only = page_catalog(&small, &Value::Null, MAX_TOOLS_PER_PAGE).expect("single page");
        assert_eq!(only.tools.len(), 3);
        assert!(only.next_cursor.is_none(), "{only:?}");
    }

    #[test]
    fn spec_009_r3e_a_changed_catalog_invalidates_its_own_cursor() {
        let catalog = mixed_catalog();
        let page = page_catalog(&catalog, &Value::Null, 2).expect("two of three entries");
        let cursor = page.next_cursor.expect("a third entry follows");

        // Same three names, one description edited: the cursor from before must not resume into it.
        let edited = Catalog::from_entries(
            [
                CatalogEntry::new(&synthetic_tool("a", "d-a", ToolSource::BuiltinOs)),
                CatalogEntry::new(&synthetic_tool(
                    "text.base64_decode",
                    "d-dup-edited",
                    ToolSource::BuiltinOs,
                )),
                CatalogEntry::new(&synthetic_tool(
                    "text.base64_decode",
                    "d-other",
                    ToolSource::NativeV2Plugin,
                )),
            ]
            .into_iter()
            .flatten()
            .collect(),
        );
        assert_ne!(
            edited.fingerprint, catalog.fingerprint,
            "the edit must move the identity"
        );
        assert_eq!(
            page_catalog(&edited, &json!(cursor), MAX_TOOLS_PER_PAGE)
                .err()
                .map(|rejection| rejection.reason()),
            Some("stale_cursor"),
            "a stale cursor is reported as stale, never as page one and never as an empty end of list"
        );

        // Dropping an entry moves the identity the same way.
        let shrunk = Catalog::from_entries(vec![CatalogEntry::new(&synthetic_tool(
            "a",
            "d-a",
            ToolSource::BuiltinOs,
        ))
        .expect("entry")]);
        assert_eq!(
            page_catalog(&shrunk, &json!(cursor), MAX_TOOLS_PER_PAGE)
                .err()
                .map(|rejection| rejection.reason()),
            Some("stale_cursor"),
            "a cursor cannot survive a catalog that shrank"
        );
    }

    #[test]
    fn spec_009_r3e_an_offset_beyond_the_last_entry_is_refused() {
        let catalog = mixed_catalog();
        // The last valid position on a three-entry catalog is index 2.
        let last = page_catalog(&catalog, &json!(cursor_at(2, &catalog)), MAX_TOOLS_PER_PAGE)
            .expect("the final entry is a real page");
        assert_eq!(page_names(&last), vec!["text.base64_decode".to_string()]);
        assert!(last.next_cursor.is_none(), "nothing follows the last entry");

        assert_eq!(
            page_catalog(&catalog, &json!(cursor_at(3, &catalog)), MAX_TOOLS_PER_PAGE)
                .err()
                .map(|rejection| rejection.reason()),
            Some("out_of_range_cursor"),
            "one past the last entry is an error, not an empty page"
        );
        assert_eq!(
            page_catalog(
                &catalog,
                &json!(cursor_at(u32::MAX, &catalog)),
                MAX_TOOLS_PER_PAGE
            )
            .err()
            .map(|rejection| rejection.reason()),
            Some("out_of_range_cursor"),
            "a huge offset must not wrap into a valid page"
        );

        // Right length, wrong fingerprint bytes: stale wins over the position check.
        let foreign = {
            let mut bytes = 0u32.to_le_bytes().to_vec();
            bytes.extend_from_slice(&[9u8; 8]);
            URL_SAFE_NO_PAD.encode(bytes)
        };
        assert_eq!(
            page_catalog(&catalog, &json!(foreign), MAX_TOOLS_PER_PAGE)
                .err()
                .map(|rejection| rejection.reason()),
            Some("stale_cursor")
        );

        // An empty catalog has no page to serve, so even offset zero is out of range.
        let empty = Catalog::from_entries(Vec::new());
        assert_eq!(
            page_catalog(&empty, &Value::Null, MAX_TOOLS_PER_PAGE)
                .err()
                .map(|rejection| rejection.reason()),
            Some("out_of_range_cursor"),
            "a null cursor on an empty catalog must not fabricate a page"
        );
    }
}
