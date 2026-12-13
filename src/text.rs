use std::borrow::Cow;

use chrono::{DateTime, FixedOffset, NaiveDate, NaiveDateTime, Utc};

/// Nepal Standard Time offset: UTC+05:45 (Kathmandu).
pub const KATHMANDU_OFFSET_SECS: i32 = 5 * 3600 + 45 * 60;

const KATHMANDU_DATETIME_FORMAT: &str = "%Y-%m-%d %I:%M %p";
const KATHMANDU_DATE_FORMAT: &str = "%Y-%m-%d";

/// Return the fixed `Asia/Kathmandu` timezone offset (`+05:45`).
pub fn kathmandu_offset() -> FixedOffset {
    FixedOffset::east_opt(KATHMANDU_OFFSET_SECS).expect("valid Kathmandu UTC+05:45 offset")
}

/// Check whether a character is a control character or a Unicode bidirectional
/// override/isolate character that could disrupt terminal rendering.
#[inline]
pub fn is_unsafe_char(c: char) -> bool {
    c.is_control()
        || matches!(
            c,
            '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}' | '\u{200E}' | '\u{200F}'
        )
}

/// Strip control and bidi-override characters from a string.
/// Returns borrowed `Cow` without allocation when no unsafe characters are present.
pub fn sanitize(s: &str) -> Cow<'_, str> {
    if s.chars().any(is_unsafe_char) {
        Cow::Owned(s.chars().filter(|c| !is_unsafe_char(*c)).collect())
    } else {
        Cow::Borrowed(s)
    }
}

fn collapse_whitespace(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn format_offset_datetime(dt: DateTime<FixedOffset>) -> String {
    dt.with_timezone(&kathmandu_offset())
        .format(KATHMANDU_DATETIME_FORMAT)
        .to_string()
}

fn format_naive_datetime(dt: NaiveDateTime) -> String {
    dt.format(KATHMANDU_DATETIME_FORMAT).to_string()
}

fn format_naive_date(date: NaiveDate) -> String {
    date.format(KATHMANDU_DATE_FORMAT).to_string()
}

fn parse_numeric_timestamp(digits: &str) -> Option<String> {
    match digits.len() {
        14 => NaiveDateTime::parse_from_str(digits, "%Y%m%d%H%M%S")
            .ok()
            .map(format_naive_datetime),
        13 => {
            let millis: i64 = digits.parse().ok()?;
            if !(1_000_000_000_000..=4_102_444_800_000).contains(&millis) {
                return None;
            }
            DateTime::<Utc>::from_timestamp_millis(millis)
                .map(|dt| format_offset_datetime(dt.fixed_offset()))
        }
        12 => NaiveDateTime::parse_from_str(digits, "%Y%m%d%H%M")
            .ok()
            .map(format_naive_datetime),
        10 => {
            let secs: i64 = digits.parse().ok()?;
            if !(1_000_000_000..=4_102_444_800).contains(&secs) {
                return None;
            }
            DateTime::<Utc>::from_timestamp(secs, 0)
                .map(|dt| format_offset_datetime(dt.fixed_offset()))
        }
        8 => NaiveDate::parse_from_str(digits, "%Y%m%d")
            .ok()
            .map(format_naive_date),
        _ => None,
    }
}

/// Format an API or session date/time string in `Asia/Kathmandu` (`UTC+05:45`)
/// using `2026-01-01 xx:xx AM/PM` (`2026-01-01` when only a calendar date is given).
///
/// Strings with an explicit timezone (`Z`, `+05:45`, `+00:00`, etc.) and Unix epoch
/// timestamps are converted to Kathmandu time. Naive strings without an offset are
/// already Kathmandu server-local timestamps and are formatted without shifting again.
pub fn format_kathmandu_timestamp(value: &str) -> String {
    let cleaned = sanitize(value);
    let trimmed = cleaned.trim();
    if trimmed.is_empty() || matches!(trimmed, "-" | "Unknown" | "N/A") {
        return trimmed.to_owned();
    }

    if let Ok(dt) = DateTime::parse_from_rfc3339(trimmed) {
        return format_offset_datetime(dt);
    }

    let normalized = collapse_whitespace(trimmed);
    for fmt in [
        "%Y-%m-%d %H:%M:%S%.f%#z",
        "%Y-%m-%d %H:%M:%S%#z",
        "%Y-%m-%dT%H:%M:%S%.f%#z",
        "%Y-%m-%dT%H:%M:%S%#z",
    ] {
        if let Ok(dt) = DateTime::parse_from_str(&normalized, fmt) {
            return format_offset_datetime(dt);
        }
    }

    if normalized.chars().all(|c| c.is_ascii_digit())
        && let Some(formatted) = parse_numeric_timestamp(&normalized)
    {
        return formatted;
    }

    const NAIVE_DATETIME_FORMATS: &[&str] = &[
        "%Y-%m-%dT%H:%M:%S%.f",
        "%Y-%m-%dT%H:%M:%S",
        "%Y-%m-%dT%H:%M",
        "%Y-%m-%d %H:%M:%S%.f",
        "%Y-%m-%d %H:%M:%S",
        "%Y-%m-%d %H:%M",
        "%Y-%m-%d %I:%M:%S %p",
        "%Y-%m-%d %I:%M %p",
        "%Y-%m-%d %I:%M:%S%p",
        "%Y-%m-%d %I:%M%p",
        "%b %d %Y %H:%M:%S",
        "%b %d %Y %H:%M",
        "%b %d %Y %I:%M:%S %p",
        "%b %d %Y %I:%M %p",
        "%b %d, %Y %H:%M:%S",
        "%b %d, %Y %H:%M",
        "%b %d, %Y %I:%M:%S %p",
        "%b %d, %Y %I:%M %p",
        "%B %d %Y %H:%M:%S",
        "%B %d %Y %H:%M",
        "%B %d %Y %I:%M:%S %p",
        "%B %d %Y %I:%M %p",
        "%B %d, %Y %H:%M:%S",
        "%B %d, %Y %H:%M",
        "%B %d, %Y %I:%M:%S %p",
        "%B %d, %Y %I:%M %p",
        "%d %b %Y %H:%M:%S",
        "%d %b %Y %H:%M",
        "%d %b %Y %I:%M:%S %p",
        "%d %b %Y %I:%M %p",
        "%d-%b-%Y %H:%M:%S",
        "%d-%b-%Y %H:%M",
        "%d-%b-%Y %I:%M:%S %p",
        "%d-%b-%Y %I:%M %p",
        "%Y/%m/%d %H:%M:%S",
        "%Y/%m/%d %H:%M",
        "%Y/%m/%d %I:%M:%S %p",
        "%Y/%m/%d %I:%M %p",
        "%d/%m/%Y %H:%M:%S",
        "%d/%m/%Y %H:%M",
        "%d/%m/%Y %I:%M:%S %p",
        "%d/%m/%Y %I:%M %p",
        "%d-%m-%Y %H:%M:%S",
        "%d-%m-%Y %H:%M",
        "%d-%m-%Y %I:%M:%S %p",
        "%d-%m-%Y %I:%M %p",
    ];
    for fmt in NAIVE_DATETIME_FORMATS {
        if let Ok(dt) = NaiveDateTime::parse_from_str(&normalized, fmt) {
            return format_naive_datetime(dt);
        }
    }

    const NAIVE_DATE_FORMATS: &[&str] = &[
        "%Y-%m-%d",
        "%Y/%m/%d",
        "%b %d %Y",
        "%b %d, %Y",
        "%B %d %Y",
        "%B %d, %Y",
        "%d %b %Y",
        "%d-%b-%Y",
        "%d/%m/%Y",
        "%d-%m-%Y",
    ];
    for fmt in NAIVE_DATE_FORMATS {
        if let Ok(date) = NaiveDate::parse_from_str(&normalized, fmt) {
            return format_naive_date(date);
        }
    }

    trimmed.to_owned()
}

/// Format a daily breakdown date using either an explicit date string or a short
/// month-day label (such as `"Dec 07"`) paired with `fallback_year`.
pub fn format_kathmandu_day(date_raw: &str, label_raw: &str, fallback_year: i32) -> String {
    let cleaned_date = sanitize(date_raw);
    let trimmed_date = cleaned_date.trim();
    if !trimmed_date.is_empty() {
        let formatted = format_kathmandu_timestamp(trimmed_date);
        if formatted != trimmed_date || NaiveDate::parse_from_str(trimmed_date, "%Y-%m-%d").is_ok()
        {
            return formatted
                .split_whitespace()
                .next()
                .unwrap_or(&formatted)
                .to_owned();
        }
    }

    let cleaned_label = sanitize(label_raw);
    let normalized = collapse_whitespace(cleaned_label.trim());
    if normalized.is_empty() {
        return String::new();
    }

    let formatted = format_kathmandu_timestamp(&normalized);
    if formatted != normalized {
        return formatted
            .split_whitespace()
            .next()
            .unwrap_or(&formatted)
            .to_owned();
    }

    let with_year = format!("{normalized} {fallback_year}");
    for fmt in ["%b %d %Y", "%B %d %Y", "%d %b %Y", "%m-%d %Y", "%m/%d %Y"] {
        if let Ok(date) = NaiveDate::parse_from_str(&with_year, fmt) {
            return format_naive_date(date);
        }
    }

    normalized
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clean_string_returns_borrowed() {
        let input = "Hello, Ncell 2026!";
        let result = sanitize(input);
        assert!(matches!(result, Cow::Borrowed(_)));
        assert_eq!(result, input);
    }

    #[test]
    fn strips_control_characters() {
        let input = "Hello\x00\x1b[31mWorld\x07!";
        let result = sanitize(input);
        assert_eq!(result, "Hello[31mWorld!");
    }

    #[test]
    fn strips_bidi_override_characters() {
        let input = "Admin\u{202E}txt.exe";
        let result = sanitize(input);
        assert_eq!(result, "Admintxt.exe");
    }

    #[test]
    fn formats_rfc3339_utc_and_offset_into_kathmandu_time() {
        assert_eq!(
            format_kathmandu_timestamp("2026-01-01T00:00:00Z"),
            "2026-01-01 05:45 AM"
        );
        assert_eq!(
            format_kathmandu_timestamp("2026-12-13T14:28:15+00:00"),
            "2026-12-13 08:13 PM"
        );
        assert_eq!(
            format_kathmandu_timestamp("2026-12-13T20:13:00+05:45"),
            "2026-12-13 08:13 PM"
        );
    }

    #[test]
    fn formats_compact_and_server_local_timestamps_without_double_shifting() {
        assert_eq!(
            format_kathmandu_timestamp("20261213204219"),
            "2026-12-13 08:42 PM"
        );
        assert_eq!(
            format_kathmandu_timestamp("Dec 28 2026 23:59:59"),
            "2026-12-28 11:59 PM"
        );
        assert_eq!(
            format_kathmandu_timestamp("Dec 12, 2026 04:44"),
            "2026-12-12 04:44 AM"
        );
        assert_eq!(
            format_kathmandu_timestamp("Dec 10, 2026 20:27"),
            "2026-12-10 08:27 PM"
        );
        assert_eq!(
            format_kathmandu_timestamp("2026-12-13T21:13:00"),
            "2026-12-13 09:13 PM"
        );
        assert_eq!(
            format_kathmandu_timestamp("2026-12-13 20:27:00"),
            "2026-12-13 08:27 PM"
        );
    }

    #[test]
    fn formats_epochs_and_date_only_values() {
        assert_eq!(
            format_kathmandu_timestamp("1767225600"),
            "2026-01-01 05:45 AM"
        );
        assert_eq!(
            format_kathmandu_timestamp("1767225600000"),
            "2026-01-01 05:45 AM"
        );
        assert_eq!(format_kathmandu_timestamp("2026-01-05"), "2026-01-05");
        assert_eq!(format_kathmandu_timestamp("Dec 07, 2026"), "2026-12-07");
        assert_eq!(format_kathmandu_day("", "Dec 07", 2026), "2026-12-07");
        assert_eq!(
            format_kathmandu_day("2026-12-07T00:00:00Z", "Dec 07", 2026),
            "2026-12-07"
        );
    }

    #[test]
    fn preserves_placeholders_and_unknown_strings() {
        assert_eq!(format_kathmandu_timestamp(""), "");
        assert_eq!(format_kathmandu_timestamp("-"), "-");
        assert_eq!(format_kathmandu_timestamp("Unknown"), "Unknown");
        assert_eq!(
            format_kathmandu_timestamp("SUN-FRI: 09:00 TILL 17:30"),
            "SUN-FRI: 09:00 TILL 17:30"
        );
    }
}
