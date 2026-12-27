//! Small functions for texts: quotes, letters without their case, and lengths of time.

use crate::clean::in_table;
use crate::tables;
use std::fmt::Write;

/// Puts a text into double quotes. A character that a terminal does not show is written as a code.
pub fn quote(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        let _ = match c {
            '"' => out.write_str("\\\""),
            '\\' => out.write_str("\\\\"),
            '\x07' => out.write_str("\\a"),
            '\x08' => out.write_str("\\b"),
            '\x0c' => out.write_str("\\f"),
            '\n' => out.write_str("\\n"),
            '\r' => out.write_str("\\r"),
            '\t' => out.write_str("\\t"),
            '\x0b' => out.write_str("\\v"),
            ' '..='~' => out.write_char(c),
            _ if in_table(tables::PRINT, c) => out.write_char(c),
            _ if c < ' ' || c == '\x7f' => write!(out, "\\x{:02x}", c as u32),
            _ if c > '\u{ffff}' => write!(out, "\\U{:08x}", c as u32),
            _ => write!(out, "\\u{:04x}", c as u32),
        };
    }
    out.push('"');
    out
}

fn one(mut chars: impl Iterator<Item = char>, or: char) -> char {
    match (chars.next(), chars.next()) {
        (Some(c), None) => c,
        _ => or,
    }
}

fn lower_char(c: char) -> char {
    if c == 'İ' {
        return 'i';
    }
    one(c.to_lowercase(), c)
}

/// The small letters of a text, each letter on its own.
pub fn lower(s: &str) -> String {
    s.chars().map(lower_char).collect()
}

/// Says if two texts are the same without the case of the letters.
pub fn same_letters(a: &str, b: &str) -> bool {
    fn fold(c: char) -> char {
        if c == 'İ' {
            return c;
        }
        lower_char(one(c.to_uppercase(), c))
    }
    a.chars().map(fold).eq(b.chars().map(fold))
}

pub fn is_letter(c: char) -> bool {
    c.is_ascii_alphabetic() || in_table(tables::LETTER, c)
}

pub fn is_digit(c: char) -> bool {
    c.is_ascii_digit() || in_table(tables::DIGIT, c)
}

/// A text, or another one when it is empty.
pub fn or<'a>(s: &'a str, other: &'a str) -> &'a str {
    if s.is_empty() {
        other
    } else {
        s
    }
}

pub const SECOND: i64 = 1_000_000_000;
pub const MINUTE: i64 = 60 * SECOND;
pub const HOUR: i64 = 60 * MINUTE;

/// Writes nanoseconds as a time such as `1h30m0s` or `35ms`.
pub fn duration(nanos: i64) -> String {
    let mut out = String::new();
    if nanos < 0 {
        out.push('-');
    }
    let n = nanos.unsigned_abs();
    let part = |n: u64, unit: u64| {
        let digits = format!("{:0width$}", n % unit, width = unit.ilog10() as usize);
        let digits = digits.trim_end_matches('0');
        if digits.is_empty() {
            format!("{}", n / unit)
        } else {
            format!("{}.{digits}", n / unit)
        }
    };
    match n {
        0 => return "0s".into(),
        1..=999 => out += &format!("{n}ns"),
        1_000..=999_999 => out += &format!("{}µs", part(n, 1_000)),
        1_000_000..=999_999_999 => out += &format!("{}ms", part(n, 1_000_000)),
        _ => {
            let seconds = n / SECOND as u64;
            let (h, m) = (seconds / 3600, seconds / 60 % 60);
            if h > 0 {
                out += &format!("{h}h");
            }
            if h > 0 || m > 0 {
                out += &format!("{m}m");
            }
            out += &format!("{}s", part(n % MINUTE as u64, SECOND as u64));
        }
    }
    out
}

/// Reads a time such as `30m`, `1h30m` or `1.5s` as nanoseconds.
pub fn parse_duration(s: &str) -> Option<i64> {
    let (negative, mut rest) = match s.as_bytes().first()? {
        b'-' => (true, &s[1..]),
        b'+' => (false, &s[1..]),
        _ => (false, s),
    };
    if rest == "0" {
        return Some(0);
    }
    if rest.is_empty() {
        return None;
    }
    let mut sum: i128 = 0;
    while !rest.is_empty() {
        let end = rest.find(|c: char| !c.is_ascii_digit() && c != '.').unwrap_or(rest.len());
        let (whole, part) = rest[..end].split_once('.').unwrap_or((&rest[..end], ""));
        if whole.is_empty() && part.is_empty() || part.contains('.') || whole.len() > 18 {
            return None;
        }
        rest = &rest[end..];
        let end = rest.find(|c: char| c.is_ascii_digit() || c == '.').unwrap_or(rest.len());
        let unit: i128 = match &rest[..end] {
            "ns" => 1,
            "us" | "µs" | "μs" => 1_000,
            "ms" => 1_000_000,
            "s" => SECOND.into(),
            "m" => MINUTE.into(),
            "h" => HOUR.into(),
            _ => return None,
        };
        rest = &rest[end..];
        sum += whole.parse::<i128>().unwrap_or(0) * unit;
        let part = &part[..part.len().min(18)];
        if !part.is_empty() {
            sum += part.parse::<i128>().ok()? * unit / 10i128.pow(part.len() as u32);
        }
    }
    i64::try_from(if negative { -sum } else { sum }).ok()
}

/// Writes a number without an exponent, and with as many digits as it needs.
pub fn number(n: f64) -> String {
    if n == 0.0 && n.is_sign_negative() {
        return "-0".into();
    }
    format!("{n}")
}

/// Reads a decimal number. A name such as `inf` is none.
pub fn parse_number(s: &str) -> Option<f64> {
    // An underscore is allowed only in numbers with a prefix, and this tool has none of them.
    if !s.chars().all(|c| matches!(c, '0'..='9' | '+' | '-' | '.' | 'e' | 'E')) {
        return None;
    }
    s.parse::<f64>().ok().filter(|n| n.is_finite())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quotes() {
        assert_eq!(quote("a \"b\"\\\n\x01\u{a0}é日\u{202e}\u{e0041}"), "\"a \\\"b\\\"\\\\\\n\\x01\\u00a0é日\\u202e\\U000e0041\"");
    }

    #[test]
    fn letters() {
        assert!(!same_letters("Straße", "strasse"));
        assert!(same_letters("ÄrgER Straße K", "äRGer Straẞe K"));
        assert!(same_letters("To Do Σς", "tO dO σσ"));
        assert_eq!(lower("ÄΣ"), "äσ");
    }

    #[test]
    fn durations() {
        for (text, nanos) in
            [("1h0m0s", HOUR), ("2m0s", 2 * MINUTE), ("1.5s", 1_500_000_000), ("35ms", 35_000_000), ("-1h0m0s", -HOUR), ("0s", 0), ("26h3m0.25s", 26 * HOUR + 3 * MINUTE + 250_000_000)]
        {
            assert_eq!(duration(nanos), text);
            assert_eq!(parse_duration(text), Some(nanos));
        }
        assert_eq!(parse_duration("8h"), Some(8 * HOUR));
        for bad in ["", "-", "5", "h", "1x", "1h m", ".s", "9999999999h"] {
            assert_eq!(parse_duration(bad), None, "{bad}");
        }
    }

    #[test]
    fn numbers() {
        assert_eq!(number(2.50), "2.5");
        assert_eq!(number(1e21), "1000000000000000000000");
        assert_eq!(parse_number("1e3").map(number).as_deref(), Some("1000"));
        for bad in ["", "NaN", "inf", "1_000", "x", "1e999"] {
            assert_eq!(parse_number(bad), None);
        }
    }
}
