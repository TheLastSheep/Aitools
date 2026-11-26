//! Name-based dispatch shared by the TBox host commands and the desktop `plugin.wasm`
//! string ABI (`SPEC-018-R9`, `SPEC-018-R13`), so both ends map modes and units identically.

use crate::{
    base64_decode, base64_encode, convert_length, epoch_to_utc, parse_text, rmb_uppercase,
    url_decode, url_encode, utc_to_epoch, LengthUnit, Result, TextMode, ToolError,
};

/// Tool names accepted by [`run_tool`].
pub const TOOL_NAMES: [&str; 3] = ["parse_text", "convert", "codec"];

const UNKNOWN_MODE: ToolError = ToolError::new("未知换算类型");
const UNKNOWN_UNIT: ToolError = ToolError::new("未知长度单位");
const UNKNOWN_CODEC: ToolError = ToolError::new("未知编解码类型");
pub(crate) const UNKNOWN_TOOL: ToolError = ToolError::new("未知工具");
const BAD_ARGUMENTS: ToolError = ToolError::new("工具参数数量不正确");

/// Quick conversion selected by the reference UI mode: `epoch`, `iso`, `length` or `rmb`.
///
/// `from` and `to` are unit codes (`mm cm m km in ft mi`) and are only read in `length` mode.
///
/// # Errors
///
/// Returns "未知换算类型" for an unknown mode, "未知长度单位" for an unknown unit in `length`
/// mode, or the error of the selected conversion.
pub fn convert(mode: &str, input: &str, from: &str, to: &str) -> Result<String> {
    match mode {
        "epoch" => epoch_to_utc(input),
        "iso" => utc_to_epoch(input),
        "length" => {
            let unit = |code: &str| LengthUnit::from_code(code).ok_or(UNKNOWN_UNIT);
            let (from, to) = (unit(from)?, unit(to)?);
            convert_length(input, from, to)
        }
        "rmb" => rmb_uppercase(input),
        _ => Err(UNKNOWN_MODE),
    }
}

/// Base64 / URL codec for the `codec_base64_url` tool.
///
/// `mode` is one of `base64_encode`, `base64_decode`, `url_encode`, `url_decode`.
///
/// # Errors
///
/// Returns "未知编解码类型" for an unknown mode, or the decoding error of the selected codec.
pub fn codec(mode: &str, input: &str) -> Result<String> {
    match mode {
        "base64_encode" => Ok(base64_encode(input)),
        "base64_decode" => base64_decode(input),
        "url_encode" => Ok(url_encode(input)),
        "url_decode" => url_decode(input),
        _ => Err(UNKNOWN_CODEC),
    }
}

/// Runs a tool by name with positional string arguments:
///
/// - `parse_text`: `[input, mode]` (see [`parse_text`] and [`TextMode::from_wire`]);
/// - `convert`: `[mode, input, from, to]` (see [`convert`]);
/// - `codec`: `[mode, input]` (see [`codec`]).
///
/// # Errors
///
/// Returns "未知工具" for a name outside [`TOOL_NAMES`], "工具参数数量不正确" for a wrong
/// argument count, or the error of the tool itself.
pub fn run_tool(tool: &str, args: &[&str]) -> Result<String> {
    match (tool, args) {
        ("parse_text", [input, mode]) => parse_text(input, TextMode::from_wire(mode)),
        ("convert", [mode, input, from, to]) => convert(mode, input, from, to),
        ("codec", [mode, input]) => codec(mode, input),
        ("parse_text" | "convert" | "codec", _) => Err(BAD_ARGUMENTS),
        _ => Err(UNKNOWN_TOOL),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spec_018_r13_dispatch_maps_modes_units_and_arity() {
        assert_eq!(
            run_tool("convert", &["epoch", "0", "m", "cm"]).as_deref(),
            Ok("1970-01-01T00:00:00.000Z")
        );
        assert_eq!(convert("length", "1", "m", "cm").as_deref(), Ok("100 cm"));
        assert_eq!(convert("length", "1", "m", "yd"), Err(UNKNOWN_UNIT));
        assert_eq!(convert("weight", "1", "m", "cm"), Err(UNKNOWN_MODE));
        assert_eq!(
            run_tool("codec", &["base64_encode", "你好"]).as_deref(),
            Ok("5L2g5aW9")
        );
        assert_eq!(
            run_tool("codec", &["url_encode", "a b&c"]).as_deref(),
            Ok("a%20b%26c")
        );
        assert_eq!(codec("hex", "x"), Err(UNKNOWN_CODEC));
        assert_eq!(run_tool("codec", &["base64_encode"]), Err(BAD_ARGUMENTS));
        assert_eq!(run_tool("eval_expression", &["1+1"]), Err(UNKNOWN_TOOL));
        assert_eq!(
            run_tool("parse_text", &["{\"a\":1}", "json"]).as_deref(),
            Ok("{\n  \"a\": 1\n}")
        );
    }
}
