//! JSON formatting and JWT decoding (`SPEC-018-R9`, reference `app/tools/text.ts`).

use base64::alphabet;
use base64::engine::{DecodePaddingMode, Engine as _, GeneralPurpose, GeneralPurposeConfig};

use crate::js::js_trim;
use crate::json::format_json;
use crate::{Result, ToolError};

/// Maximum trimmed input, in UTF-8 bytes (512 KiB).
pub const MAX_TEXT_INPUT_BYTES: usize = 512 * 1024;

/// `atob` semantics after the base64url → base64 mapping: optional padding, trailing bits ignored.
const FORGIVING_BASE64: GeneralPurpose = GeneralPurpose::new(
    &alphabet::STANDARD,
    GeneralPurposeConfig::new()
        .with_decode_allow_trailing_bits(true)
        .with_decode_padding_mode(DecodePaddingMode::Indifferent),
);

const EMPTY: ToolError = ToolError::new("请输入要解析的内容");
const TOO_LARGE: ToolError = ToolError::new("文本超过 512 KiB");
const NOT_JWT: ToolError = ToolError::new("请输入三段式 JWT");
const BAD_SEGMENT: ToolError = ToolError::new("JWT 头部或载荷格式不正确");

/// Parse mode of the JSON / JWT tool.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextMode {
    /// Validate and pretty-print JSON.
    Json,
    /// Decode (never verify) a three-segment JWT.
    Jwt,
}

impl TextMode {
    /// Maps the reference UI value: `"jwt"` selects [`TextMode::Jwt`], anything else JSON.
    #[must_use]
    pub fn from_wire(mode: &str) -> Self {
        if mode == "jwt" {
            Self::Jwt
        } else {
            Self::Json
        }
    }
}

/// Formats JSON or decodes a JWT header and payload without verifying the signature.
///
/// # Errors
///
/// Returns the reference message for empty input, input over [`MAX_TEXT_INPUT_BYTES`],
/// invalid JSON or an oversized result (JSON mode), a malformed JWT shape, or an
/// undecodable header/payload (JWT mode).
pub fn parse_text(input: &str, mode: TextMode) -> Result<String> {
    let trimmed = js_trim(input);
    if trimmed.is_empty() {
        return Err(EMPTY);
    }
    if trimmed.len() > MAX_TEXT_INPUT_BYTES {
        return Err(TOO_LARGE);
    }
    match mode {
        TextMode::Json => format_json(trimmed),
        TextMode::Jwt => {
            let parts: Vec<&str> = trimmed.split('.').collect();
            let well_formed = parts.len() == 3
                && !parts[0].is_empty()
                && !parts[1].is_empty()
                && parts.iter().all(|part| {
                    part.bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
                });
            if !well_formed {
                return Err(NOT_JWT);
            }
            let header = decode_segment(parts[0])?;
            let payload = decode_segment(parts[1])?;
            Ok(format!("头部\n{header}\n\n载荷\n{payload}"))
        }
    }
}

/// Decodes one base64url JSON segment like `atob` + `TextDecoder('utf-8', {fatal: true})`.
fn decode_segment(segment: &str) -> Result<String> {
    let standard: String = segment
        .chars()
        .map(|c| match c {
            '-' => '+',
            '_' => '/',
            other => other,
        })
        .collect();
    let bytes = FORGIVING_BASE64.decode(standard).map_err(|_| BAD_SEGMENT)?;
    // `TextDecoder` strips one leading UTF-8 BOM unless `ignoreBOM` is set.
    let bytes = bytes
        .strip_prefix(&[0xEF, 0xBB, 0xBF][..])
        .unwrap_or(&bytes);
    let decoded = std::str::from_utf8(bytes).map_err(|_| BAD_SEGMENT)?;
    format_json(decoded).map_err(|_| BAD_SEGMENT)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn input_limits_follow_trimmed_utf8_bytes() {
        assert_eq!(parse_text(" \u{3000}\n", TextMode::Json), Err(EMPTY));
        let at_limit = format!("\"{}\"", "a".repeat(MAX_TEXT_INPUT_BYTES - 2));
        assert!(parse_text(&format!("  {at_limit}  "), TextMode::Json).is_ok());
        let over = format!("\"{}\"", "a".repeat(MAX_TEXT_INPUT_BYTES - 1));
        assert_eq!(parse_text(&over, TextMode::Json), Err(TOO_LARGE));
    }

    #[test]
    fn jwt_decodes_header_and_payload_only() {
        use base64::engine::general_purpose::URL_SAFE_NO_PAD;
        let header = URL_SAFE_NO_PAD.encode(r#"{"alg":"HS256"}"#);
        let payload = URL_SAFE_NO_PAD.encode(r#"{"sub":"测试"}"#);
        let token = format!("{header}.{payload}.signature-not-checked");
        let jwt = token.as_str();
        assert_eq!(
            parse_text(jwt, TextMode::Jwt),
            Ok("头部\n{\n  \"alg\": \"HS256\"\n}\n\n载荷\n{\n  \"sub\": \"测试\"\n}".into())
        );
        assert_eq!(parse_text("a.b", TextMode::Jwt), Err(NOT_JWT));
        assert_eq!(parse_text(".e30.", TextMode::Jwt), Err(NOT_JWT));
        assert_eq!(parse_text("e30=.e30.", TextMode::Jwt), Err(NOT_JWT));
        assert_eq!(parse_text("e30.eyJ.", TextMode::Jwt), Err(BAD_SEGMENT));
        assert_eq!(TextMode::from_wire("json"), TextMode::Json);
        assert_eq!(TextMode::from_wire("other"), TextMode::Json);
    }
}
