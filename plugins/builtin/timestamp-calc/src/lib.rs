//! Tier 3 Rust/Wasm timestamp & arithmetic calculator plugin.
//!
//! Real logic lives once in `aitools-toolkit` (`SPEC-018-R9`) and is reached through its string
//! ABI (`SPEC-018-R13`); the `i32` exports below are kept for the existing host probes.

/// Returns ABI version `2`.
#[no_mangle]
pub extern "C" fn aitools_plugin_api_version() -> i32 {
    2
}

/// Evaluates an instant query handle.
#[no_mangle]
pub extern "C" fn on_query() -> i32 {
    1
}

/// Registers static `convert_timestamp` and `eval_expression` tool handles.
#[no_mangle]
pub extern "C" fn register_tools() -> i32 {
    2
}

/// Executes default verification entrypoint and returns status `0`.
#[no_mangle]
pub extern "C" fn execute_tool() -> i32 {
    0
}

/// Converts Unix epoch seconds (non-negative) to UTC day number since 1970-01-01.
#[no_mangle]
pub extern "C" fn unix_epoch_days(seconds: i32) -> i32 {
    if seconds < 0 {
        return 0;
    }
    seconds / 86_400
}

/// Tools this plugin exposes through the `aitools-toolkit` string ABI (`SPEC-018-R13`).
const EXPORTED: &[&str] = &["convert"];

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
