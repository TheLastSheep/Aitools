//! Base64 and URL component codecs for the `codec_base64_url` tool (`SPEC-018-R9`).
//!
//! The TBox reference has no codec tool; semantics follow `btoa`/`atob` over UTF-8 bytes
//! and `encodeURIComponent` / `decodeURIComponent`.

use base64::engine::general_purpose::STANDARD;
use base64::Engine as _;

use crate::{Result, ToolError};

const BAD_BASE64: ToolError = ToolError::new("Base64 格式不正确");
const BAD_URL: ToolError = ToolError::new("URL 编码格式不正确");
const NOT_UTF8: ToolError = ToolError::new("解码结果不是有效的 UTF-8 文本");

/// Encodes UTF-8 text as padded standard Base64.
#[must_use]
pub fn base64_encode(text: &str) -> String {
    STANDARD.encode(text)
}

/// Decodes padded standard Base64 into UTF-8 text.
///
/// # Errors
///
/// Returns "Base64 格式不正确" for malformed Base64, or "解码结果不是有效的 UTF-8 文本"
/// when the bytes are not valid UTF-8.
pub fn base64_decode(encoded: &str) -> Result<String> {
    let bytes = STANDARD.decode(encoded.trim()).map_err(|_| BAD_BASE64)?;
    String::from_utf8(bytes).map_err(|_| NOT_UTF8)
}

/// `encodeURIComponent`: escapes everything except `A–Z a–z 0–9 - _ . ! ~ * ' ( )`.
#[must_use]
pub fn url_encode(text: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut out = String::with_capacity(text.len() * 3);
    for b in text.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&b) {
            out.push(char::from(b));
        } else {
            out.push('%');
            out.push(char::from(HEX[usize::from(b >> 4)]));
            out.push(char::from(HEX[usize::from(b & 0x0F)]));
        }
    }
    out
}

/// `decodeURIComponent`: decodes every `%XX` escape; `+` stays literal.
///
/// # Errors
///
/// Returns "URL 编码格式不正确" for a malformed escape, or "解码结果不是有效的 UTF-8 文本"
/// when the decoded bytes are not valid UTF-8.
pub fn url_decode(encoded: &str) -> Result<String> {
    let bytes = encoded.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while let Some(&b) = bytes.get(i) {
        if b == b'%' {
            let hex = bytes
                .get(i + 1..i + 3)
                .and_then(|h| std::str::from_utf8(h).ok())
                .filter(|h| h.bytes().all(|c| c.is_ascii_hexdigit()))
                .ok_or(BAD_URL)?;
            out.push(u8::from_str_radix(hex, 16).map_err(|_| BAD_URL)?);
            i += 3;
        } else {
            out.push(b);
            i += 1;
        }
    }
    String::from_utf8(out).map_err(|_| NOT_UTF8)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_and_rejects() {
        assert_eq!(base64_encode("测试"), "5rWL6K+V");
        assert_eq!(base64_decode("5rWL6K+V"), Ok("测试".into()));
        assert_eq!(base64_decode("5rWL6K+"), Err(BAD_BASE64));
        assert_eq!(base64_decode("/w=="), Err(NOT_UTF8));
        assert_eq!(url_encode("a b&c/测!"), "a%20b%26c%2F%E6%B5%8B!");
        assert_eq!(url_decode("a%20b+%E6%B5%8B"), Ok("a b+测".into()));
        assert_eq!(url_decode("%E6%B5"), Err(NOT_UTF8));
        assert_eq!(url_decode("%zz"), Err(BAD_URL));
        assert_eq!(url_decode("%4"), Err(BAD_URL));
    }
}
