//! `SPEC-018-R13`: the shipped `plugin.wasm` of `json-codec` and `timestamp-calc` run the
//! shared `aitools-toolkit` logic inside the sandboxed host and reproduce the TBox reference.

use std::path::PathBuf;

use aitools_wasm_host::{
    StringToolReply, WasmHostError, WasmInstanceHandle, WasmPluginHost, WasmQuotas,
};

/// Fuel for the full replay: the largest fixture case (a ~520 KB JSON input) measured at
/// ~285M fuel, far over the 10M default; inputs up to 64 KiB use under 0.2M.
const REPLAY_FUEL: u64 = 400_000_000;
use serde::Deserialize;
use serde_json::Value;
use sha2::{Digest, Sha256};

#[derive(Deserialize)]
struct Fixture {
    generator: String,
    cases: Vec<Case>,
}

#[derive(Deserialize)]
struct Case {
    #[serde(rename = "fn")]
    function: String,
    args: Vec<Value>,
    ok: Option<String>,
    ok_sha256: Option<String>,
    ok_utf16_len: Option<usize>,
    err: Option<String>,
}

fn plugin(host: &WasmPluginHost, id: &str) -> WasmInstanceHandle {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../plugins/builtin")
        .join(id)
        .join("plugin.wasm");
    let mut instance = host
        .instantiate_module_file(id, path)
        .expect("plugin.wasm instantiates");
    assert!(instance.has_string_abi(), "{id} exports the string ABI");
    instance
}

fn expand(arg: &Value) -> String {
    if let Some(s) = arg.as_str() {
        return s.to_owned();
    }
    let parts = arg["repeat"].as_array().expect("repeat argument");
    let text = |i: usize| parts[i].as_str().expect("repeat string");
    let count = usize::try_from(parts[2].as_u64().expect("repeat count")).expect("count fits");
    format!("{}{}{}", text(0), text(1).repeat(count), text(3))
}

fn digest(text: &str) -> String {
    Sha256::digest(text.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

#[test]
fn spec_018_r13_builtin_wasm_replays_the_tbox_reference_fixture() {
    let raw = include_str!("../../aitools-toolkit/tests/fixtures/ts-parity.json");
    let fixture: Fixture = serde_json::from_str(raw).expect("fixture parses");
    assert_eq!(fixture.generator, "tbox/tools/toolkit-parity.mjs");

    let host = WasmPluginHost::new(WasmQuotas {
        max_fuel: REPLAY_FUEL,
        ..WasmQuotas::default()
    })
    .expect("host");
    let mut json_codec = plugin(&host, "json-codec");
    let mut timestamp = plugin(&host, "timestamp-calc");

    let mut failures = Vec::new();
    let mut ran = 0usize;
    for case in &fixture.cases {
        let args: Vec<String> = case.args.iter().map(expand).collect();
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        let instance = match case.function.as_str() {
            "parse_text" => &mut json_codec,
            "convert" => &mut timestamp,
            other => panic!("unknown fixture function {other}"),
        };
        let reply = instance
            .call_string_tool(&case.function, &args)
            .expect("string ABI call succeeds");
        ran += 1;
        let matches = match (&reply, &case.ok, &case.ok_sha256, &case.err) {
            (StringToolReply::Output(out), Some(expected), _, _) => out == expected,
            (StringToolReply::Output(out), None, Some(sha), _) => {
                let len: usize = out.chars().map(char::len_utf16).sum();
                &digest(out) == sha && Some(len) == case.ok_utf16_len
            }
            (StringToolReply::ToolError(msg), None, None, Some(expected)) => msg == expected,
            _ => false,
        };
        if !matches && failures.len() < 10 {
            let shown: String = serde_json::to_string(&case.args)
                .unwrap_or_default()
                .chars()
                .take(160)
                .collect();
            failures.push(format!("{} {shown}: got {reply:?}", case.function));
        }
    }
    assert!(ran > 4000, "fixture unexpectedly small");
    assert!(failures.is_empty(), "mismatches:\n{}", failures.join("\n"));
}

#[test]
fn spec_018_r13_builtin_wasm_codec_and_tool_boundaries() {
    let host = WasmPluginHost::with_defaults().expect("host");
    let mut json_codec = plugin(&host, "json-codec");
    let mut timestamp = plugin(&host, "timestamp-calc");

    let call = |instance: &mut WasmInstanceHandle, tool: &str, args: &[&str]| {
        instance.call_string_tool(tool, args).expect("call")
    };
    assert_eq!(
        call(&mut json_codec, "codec", &["base64_encode", "你好"]),
        StringToolReply::Output("5L2g5aW9".into())
    );
    assert_eq!(
        call(&mut json_codec, "codec", &["base64_decode", "5L2g5aW9"]),
        StringToolReply::Output("你好".into())
    );
    assert_eq!(
        call(&mut json_codec, "codec", &["url_decode", "%E4%BD%A0"]),
        StringToolReply::Output("你".into())
    );
    assert_eq!(
        call(&mut json_codec, "codec", &["base64_decode", "%%"]),
        StringToolReply::ToolError("Base64 格式不正确".into())
    );
    assert_eq!(
        call(
            &mut json_codec,
            "parse_text",
            &["{\"n\":9007199254740993}", "json"]
        ),
        StringToolReply::Output("{\n  \"n\": 9007199254740993\n}".into())
    );
    // Each plugin only answers for the tools in its own manifest.
    assert_eq!(
        call(&mut json_codec, "convert", &["rmb", "1", "m", "cm"]),
        StringToolReply::Rejected("未知工具".into())
    );
    assert_eq!(
        call(&mut timestamp, "codec", &["base64_encode", "x"]),
        StringToolReply::Rejected("未知工具".into())
    );
    assert_eq!(
        call(&mut timestamp, "convert", &["length", "1", "m", "yd"]),
        StringToolReply::ToolError("未知长度单位".into())
    );
    // Out-of-scope `eval_expression` is not silently faked.
    assert_eq!(
        call(&mut timestamp, "eval_expression", &["1+1"]),
        StringToolReply::Rejected("未知工具".into())
    );
    // The legacy `i32` probes used by the desktop shell keep working.
    assert_eq!(
        timestamp.call_i32_unary("unix_epoch_days", 86_400).ok(),
        Some(1)
    );
    assert_eq!(
        json_codec.call_i32_unary("base64_encoded_len", 5).ok(),
        Some(8)
    );
}

#[test]
fn spec_018_r13_string_calls_stay_inside_quotas() {
    let host = WasmPluginHost::with_defaults().expect("host");
    let mut json_codec = plugin(&host, "json-codec");
    // Every call is refilled to the per-call fuel budget, so many calls in a row all succeed.
    for _ in 0..200 {
        assert!(matches!(
            json_codec.call_string_tool("codec", &["url_encode", "a b"]),
            Ok(StringToolReply::Output(_))
        ));
    }
    // Oversized requests are refused by the host before touching the guest.
    let big = "x".repeat(aitools_wasm_host::MAX_STRING_REQUEST_BYTES);
    assert!(json_codec
        .call_string_tool("parse_text", &[&big, "json"])
        .is_err());
    // A module without the ABI is reported, not called blindly.
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples/plugins/aitools-plugin-devtools/plugin.wasm");
    let mut devtools = host
        .instantiate_module_file("devtools", path)
        .expect("devtools instantiates");
    assert!(!devtools.has_string_abi());
    assert!(devtools
        .call_string_tool("codec", &["url_encode", "x"])
        .is_err());
}

#[test]
fn spec_018_r13_default_fuel_traps_cleanly_on_oversized_json() {
    let raw = include_str!("../../aitools-toolkit/tests/fixtures/ts-parity.json");
    let fixture: Fixture = serde_json::from_str(raw).expect("fixture parses");
    let host = WasmPluginHost::with_defaults().expect("host");
    let mut traps = 0usize;
    for case in fixture.cases.iter().filter(|c| c.function == "parse_text") {
        let args: Vec<String> = case.args.iter().map(expand).collect();
        if args[0].len() < 100 * 1024 {
            continue;
        }
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        // A fresh instance per call, as the desktop shell does.
        let mut json_codec = plugin(&host, "json-codec");
        if let Err(e) = json_codec.call_string_tool("parse_text", &args) {
            assert!(format!("{e:?}").contains("fuel"), "unexpected error {e:?}");
            traps += 1;
            // The trapped handle refuses to run the now-undefined guest state.
            let again = json_codec.call_string_tool("codec", &["base64_encode", "ok"]);
            assert!(
                matches!(&again, Err(WasmHostError::Abi(m)) if m.contains("trapped")),
                "trapped handle reused: {again:?}"
            );
        }
    }
    // Known limit under the default SPEC-008-R3 budget: these inputs fail, they do not hang.
    assert!(
        traps > 0,
        "expected oversized JSON to exceed the default fuel budget"
    );
    let mut fresh = plugin(&host, "json-codec");
    assert_eq!(
        fresh
            .call_string_tool("codec", &["base64_encode", "ok"])
            .ok(),
        Some(StringToolReply::Output("b2s=".into()))
    );
}
