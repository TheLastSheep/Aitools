//! Token-preserving JSON formatter (`SPEC-018-R9`, reference `app/tools/json-format.ts`).
//!
//! Validation is iterative (no recursion limit), and formatting re-emits the original token
//! text, so number spelling and duplicate keys survive unchanged.

use crate::js::utf16_len;
use crate::{Result, ToolError};

/// Maximum formatted output, in UTF-16 code units (`2 * 1024 * 1024`, as in the reference).
pub const MAX_FORMATTED_JSON_UTF16: usize = 2 * 1024 * 1024;

const INVALID: ToolError = ToolError::new("JSON 格式不正确");
const TOO_LONG: ToolError = ToolError::new("格式化结果过长，请缩小输入");

/// Validates `input` as JSON and re-indents it by two spaces.
///
/// # Errors
///
/// Returns "JSON 格式不正确" for invalid JSON, or "格式化结果过长，请缩小输入" when the
/// output would exceed [`MAX_FORMATTED_JSON_UTF16`].
pub fn format_json(input: &str) -> Result<String> {
    let tokens = tokenize(input)?;
    let mut out = String::with_capacity(input.len() * 2);
    let mut depth = 0usize;
    let mut length = 0usize;
    let mut previous: Option<&str> = None;
    for token in tokens {
        let opens_after = matches!(previous, Some("{" | "["));
        let newline = if token == "}" || token == "]" {
            depth = depth.saturating_sub(1);
            !opens_after
        } else {
            opens_after || previous == Some(",")
        };
        let indent = depth;
        if token == "{" || token == "[" {
            depth += 1;
        }
        let start = out.len();
        if token == ":" {
            out.push_str(": ");
        } else {
            if newline {
                out.push('\n');
                for _ in 0..indent {
                    out.push_str("  ");
                }
            }
            out.push_str(token);
        }
        length += utf16_len(&out[start..]);
        if length > MAX_FORMATTED_JSON_UTF16 {
            return Err(TOO_LONG);
        }
        previous = Some(token);
    }
    Ok(out)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Expect {
    Value,
    ValueOrClose,
    KeyOrClose,
    Key,
    Colon,
    CommaOrClose,
    End,
}

fn after_value(stack: &[u8]) -> Expect {
    if stack.is_empty() {
        Expect::End
    } else {
        Expect::CommaOrClose
    }
}

/// Validates RFC 8259 JSON (as `JSON.parse` does) and returns its tokens.
fn tokenize(input: &str) -> Result<Vec<&str>> {
    let bytes = input.as_bytes();
    let mut tokens = Vec::new();
    let mut stack: Vec<u8> = Vec::new();
    let mut expect = Expect::Value;
    let mut i = 0usize;
    loop {
        while matches!(bytes.get(i), Some(b' ' | b'\t' | b'\n' | b'\r')) {
            i += 1;
        }
        let Some(&b) = bytes.get(i) else {
            return if expect == Expect::End {
                Ok(tokens)
            } else {
                Err(INVALID)
            };
        };
        let start = i;
        match expect {
            Expect::End => return Err(INVALID),
            Expect::Value | Expect::ValueOrClose => {
                if expect == Expect::ValueOrClose && b == b']' {
                    stack.pop();
                    i += 1;
                    expect = after_value(&stack);
                } else {
                    match b {
                        b'{' => {
                            stack.push(b'{');
                            i += 1;
                            expect = Expect::KeyOrClose;
                        }
                        b'[' => {
                            stack.push(b'[');
                            i += 1;
                            expect = Expect::ValueOrClose;
                        }
                        b'"' => {
                            i = scan_string(bytes, i)?;
                            expect = after_value(&stack);
                        }
                        b'-' | b'0'..=b'9' => {
                            i = scan_number(bytes, i)?;
                            expect = after_value(&stack);
                        }
                        _ => {
                            i = scan_literal(bytes, i)?;
                            expect = after_value(&stack);
                        }
                    }
                }
            }
            Expect::KeyOrClose | Expect::Key => {
                if expect == Expect::KeyOrClose && b == b'}' {
                    stack.pop();
                    i += 1;
                    expect = after_value(&stack);
                } else if b == b'"' {
                    i = scan_string(bytes, i)?;
                    expect = Expect::Colon;
                } else {
                    return Err(INVALID);
                }
            }
            Expect::Colon => {
                if b != b':' {
                    return Err(INVALID);
                }
                i += 1;
                expect = Expect::Value;
            }
            Expect::CommaOrClose => {
                let top = stack.last().copied().ok_or(INVALID)?;
                if b == b',' {
                    expect = if top == b'{' {
                        Expect::Key
                    } else {
                        Expect::Value
                    };
                } else if (b == b'}' && top == b'{') || (b == b']' && top == b'[') {
                    stack.pop();
                    expect = after_value(&stack);
                } else {
                    return Err(INVALID);
                }
                i += 1;
            }
        }
        // Token boundaries are ASCII bytes, so slicing cannot split a UTF-8 sequence.
        tokens.push(input.get(start..i).ok_or(INVALID)?);
    }
}

fn scan_string(bytes: &[u8], start: usize) -> Result<usize> {
    let mut i = start + 1;
    loop {
        match bytes.get(i).copied() {
            None => return Err(INVALID),
            Some(b'"') => return Ok(i + 1),
            Some(b'\\') => match bytes.get(i + 1).copied() {
                Some(b'"' | b'\\' | b'/' | b'b' | b'f' | b'n' | b'r' | b't') => i += 2,
                Some(b'u') => {
                    let hex = bytes.get(i + 2..i + 6).ok_or(INVALID)?;
                    if !hex.iter().all(u8::is_ascii_hexdigit) {
                        return Err(INVALID);
                    }
                    i += 6;
                }
                _ => return Err(INVALID),
            },
            Some(c) if c < 0x20 => return Err(INVALID),
            Some(_) => i += 1,
        }
    }
}

fn scan_digits(bytes: &[u8], mut i: usize) -> usize {
    while bytes.get(i).is_some_and(u8::is_ascii_digit) {
        i += 1;
    }
    i
}

fn scan_number(bytes: &[u8], start: usize) -> Result<usize> {
    let mut i = start;
    if bytes.get(i) == Some(&b'-') {
        i += 1;
    }
    match bytes.get(i) {
        Some(b'0') => i += 1,
        Some(b'1'..=b'9') => i = scan_digits(bytes, i + 1),
        _ => return Err(INVALID),
    }
    if bytes.get(i) == Some(&b'.') {
        let end = scan_digits(bytes, i + 1);
        if end == i + 1 {
            return Err(INVALID);
        }
        i = end;
    }
    if matches!(bytes.get(i), Some(b'e' | b'E')) {
        i += 1;
        if matches!(bytes.get(i), Some(b'+' | b'-')) {
            i += 1;
        }
        let end = scan_digits(bytes, i);
        if end == i {
            return Err(INVALID);
        }
        i = end;
    }
    Ok(i)
}

fn scan_literal(bytes: &[u8], start: usize) -> Result<usize> {
    for literal in [&b"true"[..], b"false", b"null"] {
        if bytes.get(start..start + literal.len()) == Some(literal) {
            return Ok(start + literal.len());
        }
    }
    Err(INVALID)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preserves_numbers_duplicates_and_empty_containers() {
        assert_eq!(
            format_json(r#"{"id":9007199254740993,"a":1,"a":[],"o":{}}"#),
            Ok("{\n  \"id\": 9007199254740993,\n  \"a\": 1,\n  \"a\": [],\n  \"o\": {}\n}".into())
        );
        assert_eq!(
            format_json(" [1, [2]] "),
            Ok("[\n  1,\n  [\n    2\n  ]\n]".into())
        );
        assert_eq!(format_json(r#""{,}""#), Ok(r#""{,}""#.into()));
    }

    #[test]
    fn rejects_invalid_json() {
        for bad in [
            "",
            "{",
            "[1,]",
            "{\"a\"}",
            "01",
            "1.",
            "-",
            "tru",
            "[1] 2",
            "\"\u{1}\"",
            "\"\\x\"",
            "{,}",
            "[,1]",
            "{\"a\":1,}",
            "\u{FEFF}{}",
            "NaN",
            "'a'",
        ] {
            assert_eq!(format_json(bad), Err(INVALID), "accepted {bad:?}");
        }
    }

    #[test]
    fn deep_nesting_validates_without_recursion_and_hits_output_cap() {
        let deep = format!("{}{}", "[".repeat(100_000), "]".repeat(100_000));
        assert_eq!(format_json(&deep), Err(TOO_LONG));
        let ok = format!("{}{}", "[".repeat(50), "]".repeat(50));
        assert!(format_json(&ok).is_ok());
    }
}
