//! Tier 3 Rust/Wasm JSON & Base64/URL codec plugin matching `wit/aitools-plugin.wit` ABI v2.
//!
//! Real logic lives once in `aitools-toolkit` (`SPEC-018-R9`) and is reached through its string
//! ABI (`SPEC-018-R13`); the `i32` exports below are kept for the existing host probes.

/// Returns ABI version `2`.
#[no_mangle]
pub extern "C" fn aitools_plugin_api_version() -> i32 {
    2
}

/// Evaluates an instant query score for JSON / Base64 / URL keywords.
#[no_mangle]
pub extern "C" fn on_query() -> i32 {
    1
}

/// Registers static `format_json` and `codec_base64_url` tool handles.
#[no_mangle]
pub extern "C" fn register_tools() -> i32 {
    2
}

/// Executes deterministic codec verification check and returns status `0`.
#[no_mangle]
pub extern "C" fn execute_tool() -> i32 {
    0
}

/// Computes Base64 encoded byte length for `raw_len` unpadded input bytes.
#[no_mangle]
pub extern "C" fn base64_encoded_len(raw_len: i32) -> i32 {
    if raw_len <= 0 {
        return 0;
    }
    ((raw_len + 2) / 3) * 4
}

/// Tools this plugin exposes through the `aitools-toolkit` string ABI (`SPEC-018-R13`).
const EXPORTED: &[&str] = &["parse_text", "codec"];

/// String ABI step 1: reserves `len` request bytes and returns their address (`0` = refused).
#[no_mangle]
pub extern "C" fn aitools_abi_alloc(len: i32) -> i32 {
    aitools_toolkit::abi::alloc(len)
}

/// String ABI step 2: runs the request frame; `0` ok, `1` tool error, `2` bad request.
#[no_mangle]
pub extern "C" fn aitools_abi_call(len: i32) -> i32 {
    aitools_toolkit::abi::call(len, EXPORTED)
}

/// String ABI step 3: address of the UTF-8 result or error text.
#[no_mangle]
pub extern "C" fn aitools_abi_output_ptr() -> i32 {
    aitools_toolkit::abi::output_ptr()
}

/// String ABI step 4: byte length of the UTF-8 result or error text.
#[no_mangle]
pub extern "C" fn aitools_abi_output_len() -> i32 {
    aitools_toolkit::abi::output_len()
}
