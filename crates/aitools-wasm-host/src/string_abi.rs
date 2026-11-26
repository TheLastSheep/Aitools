//! Host side of the `plugin.wasm` string ABI (`SPEC-018-R13`).
//!
//! A plugin that exports `memory`, `aitools_abi_alloc`, `aitools_abi_call`,
//! `aitools_abi_output_ptr` and `aitools_abi_output_len` can run a named tool with string
//! arguments. The request frame is each field (tool name, then arguments) as a little-endian
//! `u32` byte length followed by UTF-8 bytes. Every call starts from the full fuel budget, so
//! the `SPEC-008-R3` quota applies per tool call, and the 64 MB memory cap still holds.

use wasmtime::Memory;

use crate::{Result, WasmHostError, WasmInstanceHandle};

/// Largest request frame the host will send (mirrors the plugin-side limit).
pub const MAX_STRING_REQUEST_BYTES: usize = 1024 * 1024;

/// Result of one string-ABI tool call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StringToolReply {
    /// Status `0`: the tool's output text.
    Output(String),
    /// Status `1`: the tool's user-facing error message.
    ToolError(String),
    /// Status `2`: the plugin refused the request (malformed, or a tool it does not export).
    Rejected(String),
}

fn abi_error(message: impl Into<String>) -> WasmHostError {
    WasmHostError::Abi(message.into())
}

fn encode(tool: &str, args: &[&str]) -> Result<Vec<u8>> {
    let mut frame = Vec::new();
    for field in std::iter::once(tool).chain(args.iter().copied()) {
        let len = u32::try_from(field.len()).map_err(|_| abi_error("field too large"))?;
        frame.extend_from_slice(&len.to_le_bytes());
        frame.extend_from_slice(field.as_bytes());
    }
    if frame.len() > MAX_STRING_REQUEST_BYTES {
        return Err(abi_error(format!(
            "request of {} bytes exceeds {MAX_STRING_REQUEST_BYTES}",
            frame.len()
        )));
    }
    Ok(frame)
}

fn offset(value: i32, what: &str) -> Result<usize> {
    usize::try_from(value).map_err(|_| abi_error(format!("negative {what}")))
}

impl WasmInstanceHandle {
    /// Returns `true` when the module exports every symbol the string ABI needs.
    pub fn has_string_abi(&mut self) -> bool {
        self.memory().is_ok()
            && [
                "aitools_abi_alloc",
                "aitools_abi_call",
                "aitools_abi_output_ptr",
                "aitools_abi_output_len",
            ]
            .iter()
            .all(|name| self.instance.get_func(&mut self.store, name).is_some())
    }

    fn memory(&mut self) -> Result<Memory> {
        self.instance
            .get_memory(&mut self.store, "memory")
            .ok_or_else(|| abi_error("module does not export `memory`"))
    }

    /// Runs `tool` with `args` through the plugin's string ABI.
    ///
    /// A trap (including fuel exhaustion) leaves the guest in an undefined state, so after one
    /// the handle refuses further string calls; instantiate a fresh module instead.
    ///
    /// # Errors
    ///
    /// Returns [`WasmHostError::Abi`] when the request is too large, an ABI export or `memory`
    /// is missing, the plugin refuses the allocation, reports an unknown status, returns an
    /// out-of-bounds or non-UTF-8 output, or the handle trapped earlier;
    /// [`WasmHostError::Wasmtime`] when a call traps or runs out of fuel.
    pub fn call_string_tool(&mut self, tool: &str, args: &[&str]) -> Result<StringToolReply> {
        if self.store.data().trapped {
            return Err(abi_error(
                "instance trapped in an earlier call; instantiate a fresh module",
            ));
        }
        let reply = self.run_string_tool(tool, args);
        if matches!(reply, Err(WasmHostError::Wasmtime(_))) {
            self.store.data_mut().trapped = true;
        }
        reply
    }

    fn run_string_tool(&mut self, tool: &str, args: &[&str]) -> Result<StringToolReply> {
        let frame = encode(tool, args)?;
        let len = i32::try_from(frame.len()).map_err(|_| abi_error("request too large"))?;
        let max_fuel = self.store.data().max_fuel;
        self.store.set_fuel(max_fuel)?;
        self.store.set_epoch_deadline(1);
        let memory = self.memory()?;

        let ptr = self.call_i32_unary("aitools_abi_alloc", len)?;
        if ptr == 0 {
            return Err(abi_error("plugin refused the request allocation"));
        }
        memory
            .write(&mut self.store, offset(ptr, "request pointer")?, &frame)
            .map_err(|_| abi_error("request buffer is outside linear memory"))?;

        let status = self.call_i32_unary("aitools_abi_call", len)?;
        let out_ptr = offset(
            self.call_i32_void("aitools_abi_output_ptr")?,
            "output pointer",
        )?;
        let out_len = offset(
            self.call_i32_void("aitools_abi_output_len")?,
            "output length",
        )?;
        let bytes = out_ptr
            .checked_add(out_len)
            .and_then(|end| memory.data(&self.store).get(out_ptr..end))
            .ok_or_else(|| abi_error("output is outside linear memory"))?;
        let text = String::from_utf8(bytes.to_vec())
            .map_err(|_| abi_error("output is not valid UTF-8"))?;
        match status {
            0 => Ok(StringToolReply::Output(text)),
            1 => Ok(StringToolReply::ToolError(text)),
            2 => Ok(StringToolReply::Rejected(text)),
            other => Err(abi_error(format!("unknown status {other}"))),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spec_018_r13_host_frames_fields_and_caps_request_size() {
        assert_eq!(
            encode("codec", &["url_encode", "é"]).ok(),
            Some(
                [
                    &5u32.to_le_bytes()[..],
                    b"codec",
                    &10u32.to_le_bytes(),
                    b"url_encode",
                    &2u32.to_le_bytes(),
                    "é".as_bytes(),
                ]
                .concat()
            )
        );
        let big = "x".repeat(MAX_STRING_REQUEST_BYTES);
        assert!(matches!(
            encode("parse_text", &[&big, "json"]),
            Err(WasmHostError::Abi(_))
        ));
    }
}
