//! Safe, allocation-backed string ABI for `plugin.wasm` builds of the desktop `json-codec`
//! and `timestamp-calc` plugins (`SPEC-018-R13`).
//!
//! The host calls these through thin `#[no_mangle]` exports in each plugin crate:
//!
//! 1. `aitools_abi_alloc(len) -> ptr`: reserve `len` bytes of request buffer;
//! 2. the host writes the request frame at `ptr` in linear memory;
//! 3. `aitools_abi_call(len) -> status`: decode and run, `0` ok, `1` tool error, `2` bad
//!    request or tool not exported by this plugin;
//! 4. `aitools_abi_output_ptr()` / `aitools_abi_output_len()`: the UTF-8 result or error text.
//!
//! A request frame is a sequence of fields, each a little-endian `u32` byte length followed by
//! UTF-8 bytes; the first field is the tool name, the rest are [`run_tool`] arguments.
//! No `unsafe` is needed: the plugin only hands out the address of a buffer it owns.

use std::sync::{Mutex, PoisonError};

use crate::dispatch::UNKNOWN_TOOL;
use crate::{run_tool, ToolError};

/// Upper bound for a request frame (the 512 KiB text limit plus headroom for fields).
pub const MAX_REQUEST_BYTES: usize = 1024 * 1024;
/// Maximum number of fields (tool name + arguments) in one request.
pub const MAX_FIELDS: usize = 8;

/// `aitools_abi_call` status: the tool returned a result.
pub const STATUS_OK: i32 = 0;
/// `aitools_abi_call` status: the tool returned its user-facing error.
pub const STATUS_TOOL_ERROR: i32 = 1;
/// `aitools_abi_call` status: malformed frame, or a tool this plugin does not export.
pub const STATUS_BAD_REQUEST: i32 = 2;

const BAD_FRAME: ToolError = ToolError::new("插件请求格式不正确");

static REQUEST: Mutex<Vec<u8>> = Mutex::new(Vec::new());
static OUTPUT: Mutex<Vec<u8>> = Mutex::new(Vec::new());

/// Encodes a request frame (tool name followed by arguments).
#[must_use]
pub fn encode_request(tool: &str, args: &[&str]) -> Vec<u8> {
    let mut out = Vec::new();
    for field in std::iter::once(tool).chain(args.iter().copied()) {
        let len = u32::try_from(field.len()).unwrap_or(u32::MAX);
        out.extend_from_slice(&len.to_le_bytes());
        out.extend_from_slice(field.as_bytes());
    }
    out
}

/// Decodes a request frame into its UTF-8 fields.
///
/// # Errors
///
/// Returns "插件请求格式不正确" for an empty or truncated frame, more than [`MAX_FIELDS`]
/// fields, or a field that is not UTF-8.
pub fn decode_request(frame: &[u8]) -> Result<Vec<&str>, ToolError> {
    let mut fields = Vec::new();
    let mut rest = frame;
    while !rest.is_empty() {
        let (head, tail) = rest.split_at_checked(4).ok_or(BAD_FRAME)?;
        let mut len = [0u8; 4];
        len.copy_from_slice(head);
        let len = usize::try_from(u32::from_le_bytes(len)).map_err(|_| BAD_FRAME)?;
        let (field, tail) = tail.split_at_checked(len).ok_or(BAD_FRAME)?;
        fields.push(std::str::from_utf8(field).map_err(|_| BAD_FRAME)?);
        if fields.len() > MAX_FIELDS {
            return Err(BAD_FRAME);
        }
        rest = tail;
    }
    if fields.is_empty() {
        return Err(BAD_FRAME);
    }
    Ok(fields)
}

/// Decodes `frame`, refuses tools outside `exported`, and runs the tool.
///
/// Returns `(status, text)` where `text` is the result or the user-facing error message.
#[must_use]
pub fn handle_request(frame: &[u8], exported: &[&str]) -> (i32, String) {
    let fields = match decode_request(frame) {
        Ok(fields) => fields,
        Err(e) => return (STATUS_BAD_REQUEST, e.message().to_owned()),
    };
    let Some((tool, args)) = fields.split_first() else {
        return (STATUS_BAD_REQUEST, BAD_FRAME.message().to_owned());
    };
    if !exported.contains(tool) {
        return (STATUS_BAD_REQUEST, UNKNOWN_TOOL.message().to_owned());
    }
    match run_tool(tool, args) {
        Ok(out) => (STATUS_OK, out),
        Err(e) => (STATUS_TOOL_ERROR, e.message().to_owned()),
    }
}

fn address(bytes: &[u8]) -> i32 {
    // Linear-memory offsets fit in `i32` on `wasm32`; elsewhere the value is meaningless.
    i32::try_from(bytes.as_ptr() as usize).unwrap_or(0)
}

/// Body of `aitools_abi_alloc`: resizes the request buffer to `len` zero bytes and returns its
/// address, or `0` when `len` is negative or over [`MAX_REQUEST_BYTES`].
#[must_use]
pub fn alloc(len: i32) -> i32 {
    let Ok(len) = usize::try_from(len) else {
        return 0;
    };
    if len > MAX_REQUEST_BYTES {
        return 0;
    }
    let mut request = REQUEST.lock().unwrap_or_else(PoisonError::into_inner);
    request.clear();
    request.resize(len, 0);
    address(&request)
}

/// Body of `aitools_abi_call`: runs the first `len` request bytes against `exported` tools and
/// stores the result text for [`output_ptr`] / [`output_len`].
#[must_use]
pub fn call(len: i32, exported: &[&str]) -> i32 {
    let request = REQUEST.lock().unwrap_or_else(PoisonError::into_inner);
    let frame = usize::try_from(len).ok().and_then(|len| request.get(..len));
    let (status, text) = match frame {
        Some(frame) => handle_request(frame, exported),
        None => (STATUS_BAD_REQUEST, BAD_FRAME.message().to_owned()),
    };
    drop(request);
    *OUTPUT.lock().unwrap_or_else(PoisonError::into_inner) = text.into_bytes();
    status
}

/// Body of `aitools_abi_output_ptr`: address of the last result text.
#[must_use]
pub fn output_ptr() -> i32 {
    address(&OUTPUT.lock().unwrap_or_else(PoisonError::into_inner))
}

/// Body of `aitools_abi_output_len`: byte length of the last result text.
#[must_use]
pub fn output_len() -> i32 {
    let output = OUTPUT.lock().unwrap_or_else(PoisonError::into_inner);
    i32::try_from(output.len()).unwrap_or(i32::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spec_018_r13_frames_round_trip_and_reject_malformed_input() {
        let frame = encode_request("convert", &["rmb", "10001.02", "m", "cm"]);
        assert_eq!(
            decode_request(&frame),
            Ok(vec!["convert", "rmb", "10001.02", "m", "cm"])
        );
        assert_eq!(
            handle_request(&frame, &["convert"]),
            (STATUS_OK, "壹万零壹元零贰分".to_owned())
        );
        assert_eq!(
            handle_request(
                &encode_request("convert", &["epoch", "x", "m", "cm"]),
                &["convert"]
            ),
            (STATUS_TOOL_ERROR, "请输入有效的 Unix 时间戳".to_owned())
        );
        // A plugin only exposes its own tools.
        assert_eq!(
            handle_request(&frame, &["parse_text", "codec"]),
            (STATUS_BAD_REQUEST, "未知工具".to_owned())
        );
        assert_eq!(decode_request(&[]), Err(BAD_FRAME));
        assert_eq!(decode_request(&frame[..frame.len() - 1]), Err(BAD_FRAME));
        assert_eq!(decode_request(&[1, 0, 0, 0, 0xff]), Err(BAD_FRAME));
        let many: Vec<&str> = vec!["x"; MAX_FIELDS];
        assert_eq!(decode_request(&encode_request("t", &many)), Err(BAD_FRAME));
    }

    #[test]
    fn spec_018_r13_buffers_carry_request_and_output() {
        assert_eq!(alloc(-1), 0);
        assert_eq!(
            alloc(i32::try_from(MAX_REQUEST_BYTES + 1).unwrap_or(i32::MAX)),
            0
        );
        let frame = encode_request("codec", &["base64_encode", "hi"]);
        let len = i32::try_from(frame.len()).unwrap_or(0);
        let _ = alloc(len);
        REQUEST
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .copy_from_slice(&frame);
        assert_eq!(call(len, &["codec"]), STATUS_OK);
        assert_eq!(output_len(), 4);
        assert_eq!(
            *OUTPUT.lock().unwrap_or_else(PoisonError::into_inner),
            b"aGk=".to_vec()
        );
        assert_eq!(call(len + 1, &["codec"]), STATUS_BAD_REQUEST);
    }
}
