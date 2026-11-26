//! Offline timestamp and length conversion (`SPEC-018-R9`, reference `app/tools/convert.ts`).

use crate::civil::{days_from_civil, days_in_month, iso_string, MS_PER_DAY};
use crate::js::{js_trim, number_to_string, round_significant};
use crate::{Result, ToolError};

/// ECMAScript time value limit: ±8.64e15 ms (±100,000,000 days around the epoch).
pub const MAX_EPOCH_MS: i64 = 8_640_000_000_000_000;

const BAD_EPOCH: ToolError = ToolError::new("请输入有效的 Unix 时间戳");
const EPOCH_RANGE: ToolError = ToolError::new("时间戳超出范围");
const BAD_ISO: ToolError = ToolError::new("请输入带 Z 的 UTC 日期时间");
const NO_SUCH_TIME: ToolError = ToolError::new("日期或时间不存在");
const BAD_DECIMAL: ToolError = ToolError::new("请输入十进制数值");

fn all_digits(s: &str) -> bool {
    s.bytes().all(|b| b.is_ascii_digit())
}

/// Converts a Unix timestamp to `Date#toISOString` form.
///
/// Accepts `-?\d{1,16}` with an optional `ms` suffix. Exactly 13 digits or the `ms` suffix
/// means milliseconds; otherwise seconds.
///
/// # Errors
///
/// Returns "请输入有效的 Unix 时间戳" for malformed input, or "时间戳超出范围" beyond
/// [`MAX_EPOCH_MS`].
pub fn epoch_to_utc(input: &str) -> Result<String> {
    let value = js_trim(input);
    let (number, has_ms) = match value.strip_suffix("ms") {
        Some(rest) => (rest, true),
        None => (value, false),
    };
    let digits = number.strip_prefix('-').unwrap_or(number);
    if !(1..=16).contains(&digits.len()) || !all_digits(digits) {
        return Err(BAD_EPOCH);
    }
    let millis = has_ms || digits.len() == 13;
    let parsed: i128 = number.parse().map_err(|_| BAD_EPOCH)?;
    let ms = if millis { parsed } else { parsed * 1000 };
    if ms.abs() > i128::from(MAX_EPOCH_MS) {
        return Err(EPOCH_RANGE);
    }
    let ms = i64::try_from(ms).map_err(|_| EPOCH_RANGE)?;
    Ok(iso_string(ms))
}

fn two(s: &str, at: usize) -> Option<u32> {
    s.get(at..at + 2)?.parse().ok()
}

/// Converts `YYYY-MM-DDTHH:MM:SS(.f{1,3})?Z` to `"<ms> ms\n<seconds> s"`.
///
/// # Errors
///
/// Returns "请输入带 Z 的 UTC 日期时间" for any other shape, or "日期或时间不存在" for a
/// date or time that does not exist (including `24:00:00` and leap seconds).
pub fn utc_to_epoch(input: &str) -> Result<String> {
    let value = js_trim(input);
    let b = value.as_bytes();
    let shape = b.len() >= 20
        && b.last() == Some(&b'Z')
        && b.get(4) == Some(&b'-')
        && b.get(7) == Some(&b'-')
        && b.get(10) == Some(&b'T')
        && b.get(13) == Some(&b':')
        && b.get(16) == Some(&b':')
        && [0..4, 5..7, 8..10, 11..13, 14..16, 17..19]
            .into_iter()
            .all(|r| value.get(r).is_some_and(all_digits));
    if !shape {
        return Err(BAD_ISO);
    }
    let fraction = match value.get(19..value.len() - 1) {
        Some("") => "",
        Some(f) => {
            let digits = f.strip_prefix('.').ok_or(BAD_ISO)?;
            if !(1..=3).contains(&digits.len()) || !all_digits(digits) {
                return Err(BAD_ISO);
            }
            digits
        }
        None => return Err(BAD_ISO),
    };
    let year: i64 = value
        .get(0..4)
        .and_then(|y| y.parse().ok())
        .ok_or(BAD_ISO)?;
    let fields = (
        two(value, 5),
        two(value, 8),
        two(value, 11),
        two(value, 14),
        two(value, 17),
    );
    let (Some(month), Some(day), Some(hour), Some(minute), Some(second)) = fields else {
        return Err(BAD_ISO);
    };
    if !(1..=12).contains(&month)
        || day == 0
        || day > days_in_month(year, month)
        || hour > 23
        || minute > 59
        || second > 59
    {
        return Err(NO_SUCH_TIME);
    }
    let millis: i64 = format!("{fraction:0<3}").parse().map_err(|_| BAD_ISO)?;
    let ms = days_from_civil(year, month, day) * MS_PER_DAY
        + i64::from(hour) * 3_600_000
        + i64::from(minute) * 60_000
        + i64::from(second) * 1000
        + millis;
    Ok(format!("{ms} ms\n{} s", ms.div_euclid(1000)))
}

/// Length unit of the converter.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LengthUnit {
    /// Millimetre.
    Millimetre,
    /// Centimetre.
    Centimetre,
    /// Metre.
    Metre,
    /// Kilometre.
    Kilometre,
    /// International inch.
    Inch,
    /// International foot.
    Foot,
    /// International mile.
    Mile,
}

impl LengthUnit {
    /// All units in reference UI order.
    pub const ALL: [Self; 7] = [
        Self::Millimetre,
        Self::Centimetre,
        Self::Metre,
        Self::Kilometre,
        Self::Inch,
        Self::Foot,
        Self::Mile,
    ];

    /// Parses the reference unit code (`mm cm m km in ft mi`).
    #[must_use]
    pub fn from_code(code: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|unit| unit.code() == code)
    }

    /// Reference unit code.
    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            Self::Millimetre => "mm",
            Self::Centimetre => "cm",
            Self::Metre => "m",
            Self::Kilometre => "km",
            Self::Inch => "in",
            Self::Foot => "ft",
            Self::Mile => "mi",
        }
    }

    const fn metres(self) -> f64 {
        match self {
            Self::Millimetre => 0.001,
            Self::Centimetre => 0.01,
            Self::Metre => 1.0,
            Self::Kilometre => 1000.0,
            Self::Inch => 0.0254,
            Self::Foot => 0.3048,
            Self::Mile => 1609.344,
        }
    }
}

/// Converts a decimal length, rounding to 12 significant digits like the reference.
///
/// # Errors
///
/// Returns "请输入十进制数值" unless the input matches `-?\d+(\.\d+)?`.
pub fn convert_length(input: &str, from: LengthUnit, to: LengthUnit) -> Result<String> {
    let value = js_trim(input);
    let unsigned = value.strip_prefix('-').unwrap_or(value);
    let (integer, fraction) = unsigned.split_once('.').unwrap_or((unsigned, ""));
    let decimal = !integer.is_empty()
        && all_digits(integer)
        && all_digits(fraction)
        && (fraction.is_empty() != unsigned.contains('.'));
    if !decimal {
        return Err(BAD_DECIMAL);
    }
    let number: f64 = value.parse().map_err(|_| BAD_DECIMAL)?;
    let length = number * from.metres() / to.metres();
    Ok(format!(
        "{} {}",
        number_to_string(round_significant(length, 12)),
        to.code()
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn epoch_units_and_range() {
        assert_eq!(epoch_to_utc("0"), Ok("1970-01-01T00:00:00.000Z".into()));
        assert_eq!(
            epoch_to_utc("1700000000000"),
            Ok("2023-11-14T22:13:20.000Z".into())
        );
        assert_eq!(
            epoch_to_utc("1500ms"),
            Ok("1970-01-01T00:00:01.500Z".into())
        );
        assert_eq!(epoch_to_utc("-1"), Ok("1969-12-31T23:59:59.000Z".into()));
        assert_eq!(
            epoch_to_utc("8640000000000"),
            Ok("2243-10-17T00:00:00.000Z".into())
        );
        assert_eq!(epoch_to_utc("8640000000000000"), Err(EPOCH_RANGE));
        assert_eq!(
            epoch_to_utc("8640000000000000ms"),
            Ok("+275760-09-13T00:00:00.000Z".into())
        );
        assert_eq!(epoch_to_utc("8640000000000001ms"), Err(EPOCH_RANGE));
        assert_eq!(
            epoch_to_utc("-8640000000000000ms"),
            Ok("-271821-04-20T00:00:00.000Z".into())
        );
        for bad in [
            "",
            "ms",
            "-",
            "1.5",
            "12345678901234567",
            "1s",
            "+1",
            "1 ms",
        ] {
            assert_eq!(epoch_to_utc(bad), Err(BAD_EPOCH), "accepted {bad:?}");
        }
    }

    #[test]
    fn iso_validation() {
        assert_eq!(
            utc_to_epoch("1970-01-01T00:00:01.5Z"),
            Ok("1500 ms\n1 s".into())
        );
        assert_eq!(
            utc_to_epoch("1969-12-31T23:59:59.999Z"),
            Ok("-1 ms\n-1 s".into())
        );
        assert_eq!(
            utc_to_epoch("2024-02-29T12:00:00Z"),
            Ok("1709208000000 ms\n1709208000 s".into())
        );
        for missing in [
            "2023-02-29T00:00:00Z",
            "2026-13-01T00:00:00Z",
            "2026-01-01T24:00:00Z",
            "2026-01-01T00:00:60Z",
        ] {
            assert_eq!(
                utc_to_epoch(missing),
                Err(NO_SUCH_TIME),
                "accepted {missing:?}"
            );
        }
        for bad in [
            "2026-01-01T00:00:00",
            "2026-01-01 00:00:00Z",
            "2026-01-01T00:00:00.1234Z",
            "2026-01-01T00:00:00.Z",
        ] {
            assert_eq!(utc_to_epoch(bad), Err(BAD_ISO), "accepted {bad:?}");
        }
    }

    #[test]
    fn length_rounding() {
        let m = LengthUnit::Metre;
        let cm = LengthUnit::Centimetre;
        assert_eq!(convert_length("1", m, cm), Ok("100 cm".into()));
        assert_eq!(
            convert_length("1", LengthUnit::Mile, LengthUnit::Foot),
            Ok("5280 ft".into())
        );
        assert_eq!(convert_length("-0", m, cm), Ok("0 cm".into()));
        for bad in ["", ".5", "1.", "1e3", "+1", "--1"] {
            assert_eq!(
                convert_length(bad, m, cm),
                Err(BAD_DECIMAL),
                "accepted {bad:?}"
            );
        }
        assert_eq!(LengthUnit::from_code("in"), Some(LengthUnit::Inch));
        assert_eq!(LengthUnit::from_code("yd"), None);
    }
}
