//! Exact RMB amount in Chinese uppercase (`SPEC-018-R9`, reference `rmb` in `app/tools/convert.ts`).

use crate::js::js_trim;
use crate::{Result, ToolError};

const DIGITS: [&str; 10] = ["零", "壹", "贰", "叁", "肆", "伍", "陆", "柒", "捌", "玖"];
const IN_GROUP: [&str; 4] = ["仟", "佰", "拾", ""];
const GROUP: [&str; 3] = ["", "万", "亿"];
const INVALID: ToolError = ToolError::new("金额应为非负十进制数，最多 12 位整数和两位小数");

fn digit(b: u8) -> &'static str {
    DIGITS[usize::from(b.saturating_sub(b'0')).min(9)]
}

/// Renders a non-negative decimal yuan amount (≤ 12 integer digits, ≤ 2 decimals) exactly.
///
/// # Errors
///
/// Returns "金额应为非负十进制数，最多 12 位整数和两位小数" for any other input.
pub fn rmb_uppercase(input: &str) -> Result<String> {
    let value = js_trim(input);
    let (integer, fraction) = value.split_once('.').unwrap_or((value, ""));
    let digits_only = |s: &str| s.bytes().all(|b| b.is_ascii_digit());
    if !(1..=12).contains(&integer.len())
        || !digits_only(integer)
        || (value.contains('.') && !(1..=2).contains(&fraction.len()))
        || !digits_only(fraction)
    {
        return Err(INVALID);
    }
    let whole = integer.trim_start_matches('0');
    let whole = if whole.is_empty() { "0" } else { whole };
    let padded = format!("{}{whole}", "0".repeat((4 - whole.len() % 4) % 4));
    let groups: Vec<&[u8]> = padded.as_bytes().chunks(4).collect();
    let mut label = String::new();
    let mut skipped = false;
    for (index, group) in groups.iter().enumerate() {
        if group.iter().all(|&b| b == b'0') {
            skipped = !label.is_empty();
            continue;
        }
        if !label.is_empty() && (skipped || group.first() == Some(&b'0')) {
            label.push_str(DIGITS[0]);
        }
        let mut pending_zero = false;
        let mut part = String::new();
        for (position, &b) in group.iter().enumerate() {
            if b == b'0' {
                pending_zero = !part.is_empty();
                continue;
            }
            if pending_zero {
                part.push_str(DIGITS[0]);
            }
            part.push_str(digit(b));
            part.push_str(IN_GROUP[position]);
            pending_zero = false;
        }
        label.push_str(&part);
        label.push_str(GROUP[groups.len() - index - 1]);
        skipped = false;
    }
    let fraction = fraction.as_bytes();
    let jiao = fraction.first().copied().unwrap_or(b'0');
    let fen = fraction.get(1).copied().unwrap_or(b'0');
    let yuan = if label.is_empty() { DIGITS[0] } else { &label };
    if jiao == b'0' && fen == b'0' {
        return Ok(format!("{yuan}元整"));
    }
    let mut minor = String::new();
    if jiao != b'0' {
        minor.push_str(digit(jiao));
        minor.push('角');
    }
    if fen != b'0' {
        if jiao == b'0' && !label.is_empty() {
            minor.push_str(DIGITS[0]);
        }
        minor.push_str(digit(fen));
        minor.push('分');
    }
    Ok(format!("{yuan}元{minor}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_reference_examples() {
        assert_eq!(rmb_uppercase("10001.02"), Ok("壹万零壹元零贰分".into()));
        assert_eq!(rmb_uppercase("0"), Ok("零元整".into()));
        assert_eq!(rmb_uppercase("0.05"), Ok("零元伍分".into()));
        assert_eq!(rmb_uppercase("100000001"), Ok("壹亿零壹元整".into()));
        assert_eq!(
            rmb_uppercase("999999999999.99"),
            Ok("玖仟玖佰玖拾玖亿玖仟玖佰玖拾玖万玖仟玖佰玖拾玖元玖角玖分".into())
        );
        for bad in ["", "-1", "1.", ".5", "1.234", "1234567890123", "1e3", "１"] {
            assert_eq!(rmb_uppercase(bad), Err(INVALID), "accepted {bad:?}");
        }
    }
}
