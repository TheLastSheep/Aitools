//! ECMAScript semantics needed for parity with the TBox TypeScript reference.

/// `String.prototype.trim` whitespace: `WhiteSpace` + `LineTerminator` (ECMA-262 §12.2–12.3).
///
/// Differs from [`str::trim`]: U+FEFF is trimmed, U+0085 is not.
fn is_js_whitespace(c: char) -> bool {
    matches!(
        c,
        '\u{9}'..='\u{D}'
            | ' '
            | '\u{A0}'
            | '\u{1680}'
            | '\u{2000}'..='\u{200A}'
            | '\u{2028}'
            | '\u{2029}'
            | '\u{202F}'
            | '\u{205F}'
            | '\u{3000}'
            | '\u{FEFF}'
    )
}

/// `String.prototype.trim`.
pub(crate) fn js_trim(s: &str) -> &str {
    s.trim_matches(is_js_whitespace)
}

/// Length in UTF-16 code units (`String.prototype.length`).
pub(crate) fn utf16_len(s: &str) -> usize {
    s.chars().map(char::len_utf16).sum()
}

/// `Number(x.toPrecision(precision))`: rounds the exact binary value to `precision`
/// significant digits, ties away from zero (ECMA-262 `Number.prototype.toPrecision`).
pub(crate) fn round_significant(x: f64, precision: usize) -> f64 {
    if x == 0.0 {
        return 0.0;
    }
    if !x.is_finite() || precision == 0 {
        return x;
    }
    // 1100 fractional digits exceed the longest exact expansion of any f64 (767 digits).
    let exact = format!("{:.*e}", 1100, x.abs());
    let Some((mantissa, exponent)) = exact.split_once('e') else {
        return x;
    };
    let Ok(mut exponent) = exponent.parse::<i32>() else {
        return x;
    };
    let digits: Vec<u8> = mantissa.bytes().filter(u8::is_ascii_digit).collect();
    if digits.len() <= precision {
        return x;
    }
    let mut kept = digits[..precision].to_vec();
    if digits[precision] >= b'5' {
        let mut carry = true;
        for digit in kept.iter_mut().rev() {
            if *digit == b'9' {
                *digit = b'0';
            } else {
                *digit += 1;
                carry = false;
                break;
            }
        }
        if carry {
            kept.insert(0, b'1');
            kept.truncate(precision);
            exponent += 1;
        }
    }
    let (head, tail) = kept.split_at(1);
    let text = format!(
        "{}{}.{}e{exponent}",
        if x < 0.0 { "-" } else { "" },
        char::from(head[0]),
        String::from_utf8_lossy(tail)
    );
    text.parse::<f64>().unwrap_or(x)
}

/// `Number.prototype.toString(10)` (ECMA-262 `Number::toString`).
pub(crate) fn number_to_string(x: f64) -> String {
    if x.is_nan() {
        return "NaN".into();
    }
    if x == 0.0 {
        return "0".into();
    }
    if x.is_infinite() {
        return if x > 0.0 { "Infinity" } else { "-Infinity" }.into();
    }
    let sign = if x < 0.0 { "-" } else { "" };
    // `{:e}` yields the shortest round-trip digits, as `Number::toString` requires.
    let sci = format!("{:e}", x.abs());
    let (mantissa, exponent) = sci.split_once('e').unwrap_or((sci.as_str(), "0"));
    let digits: String = mantissa.chars().filter(char::is_ascii_digit).collect();
    let exponent: i64 = exponent.parse().unwrap_or(0);
    let k = i64::try_from(digits.len()).unwrap_or(i64::MAX);
    let n = exponent + 1;
    let body = if k <= n && n <= 21 {
        format!(
            "{digits}{}",
            "0".repeat(usize::try_from(n - k).unwrap_or(0))
        )
    } else if 0 < n && n <= 21 {
        let split = usize::try_from(n).unwrap_or(0);
        format!("{}.{}", &digits[..split], &digits[split..])
    } else if -6 < n && n <= 0 {
        format!("0.{}{digits}", "0".repeat(usize::try_from(-n).unwrap_or(0)))
    } else {
        let e = n - 1;
        let (head, tail) = digits.split_at(1);
        let dot = if tail.is_empty() { "" } else { "." };
        let e_sign = if e >= 0 { "+" } else { "-" };
        format!("{head}{dot}{tail}e{e_sign}{}", e.abs())
    };
    format!("{sign}{body}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trim_matches_ecmascript_set() {
        assert_eq!(js_trim("\u{FEFF}\u{3000} a \u{A0}"), "a");
        assert_eq!(js_trim("\u{85}a"), "\u{85}a");
    }

    #[test]
    fn number_to_string_follows_ecmascript() {
        assert_eq!(number_to_string(1e21), "1e+21");
        assert_eq!(number_to_string(1e20), "100000000000000000000");
        assert_eq!(number_to_string(0.000001), "0.000001");
        assert_eq!(number_to_string(1e-7), "1e-7");
        assert_eq!(number_to_string(-2.54), "-2.54");
        assert_eq!(number_to_string(1.5e-10), "1.5e-10");
    }

    #[test]
    fn round_significant_breaks_exact_ties_away_from_zero() {
        assert_eq!(
            round_significant(1_000_000_000_000.5, 13),
            1_000_000_000_001.0
        );
        assert_eq!(
            round_significant(-1_000_000_000_000.5, 13),
            -1_000_000_000_001.0
        );
        assert_eq!(round_significant(0.1 + 0.2, 12), 0.3);
        assert_eq!(
            round_significant(999_999_999_999.9, 12),
            1_000_000_000_000.0
        );
    }
}
