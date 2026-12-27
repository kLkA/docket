use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// A point in time, in UTC.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct Time {
    /// Seconds since 1970.
    pub seconds: i64,
    pub nanos: u32,
}

/// The first moment of the year 1. A value that was never set has it.
const ZERO: i64 = -62_135_596_800;

impl Time {
    pub const ZERO: Time = Time { seconds: ZERO, nanos: 0 };

    pub fn at(seconds: i64) -> Time {
        Time { seconds, nanos: 0 }
    }

    pub fn now() -> Time {
        SystemTime::now().into()
    }

    pub fn is_zero(self) -> bool {
        self == Time::ZERO
    }

    /// The time without the parts of a second.
    pub fn whole(self) -> Time {
        Time::at(self.seconds)
    }

    /// Adds nanoseconds.
    #[allow(clippy::should_implement_trait)] // the sign + would not say that this counts nanoseconds
    pub fn add(self, nanos: i64) -> Time {
        let sum = i64::from(self.nanos) + nanos % 1_000_000_000;
        Time { seconds: self.seconds + nanos / 1_000_000_000 + sum.div_euclid(1_000_000_000), nanos: sum.rem_euclid(1_000_000_000) as u32 }
    }

    /// The nanoseconds from another time to this one.
    pub fn since(self, other: Time) -> i64 {
        (self.seconds.saturating_sub(other.seconds)).saturating_mul(1_000_000_000).saturating_add(i64::from(self.nanos) - i64::from(other.nanos))
    }

    /// Year, month, day, hour, minute and second.
    pub fn parts(self) -> (i64, u32, u32, u32, u32, u32) {
        let days = self.seconds.div_euclid(86400);
        let of_day = self.seconds.rem_euclid(86400) as u32;
        // The civil calendar from a count of days, with years that begin in March.
        let z = days + 719_468;
        let era = z.div_euclid(146_097);
        let doe = z.rem_euclid(146_097);
        let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
        let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
        let mp = (5 * doy + 2) / 153;
        let month = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
        let year = yoe + era * 400 + i64::from(month <= 2);
        (year, month, (doy - (153 * mp + 2) / 5 + 1) as u32, of_day / 3600, of_day / 60 % 60, of_day % 60)
    }

    /// The time for a date and a time of the day in UTC, or None when there is no such one.
    pub fn from_parts(year: i64, month: u32, day: u32, hour: u32, minute: u32, second: u32) -> Option<Time> {
        let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
        let length = match month {
            2 => 28 + u32::from(leap),
            4 | 6 | 9 | 11 => 30,
            1..=12 => 31,
            _ => return None,
        };
        if day == 0 || day > length || hour > 23 || minute > 59 || second > 59 {
            return None;
        }
        let y = year - i64::from(month <= 2);
        let era = y.div_euclid(400);
        let yoe = y.rem_euclid(400);
        let mp = i64::from(if month > 2 { month - 3 } else { month + 9 });
        let doe = yoe * 365 + yoe / 4 - yoe / 100 + (153 * mp + 2) / 5 + i64::from(day) - 1;
        Some(Time::at((era * 146_097 + doe - 719_468) * 86400 + i64::from(hour) * 3600 + i64::from(minute) * 60 + i64::from(second)))
    }

    /// The date alone, such as 2030-01-31.
    pub fn date(self) -> String {
        let (y, m, d, ..) = self.parts();
        format!("{y:04}-{m:02}-{d:02}")
    }

    /// The form of RFC 3339 without parts of a second.
    pub fn rfc3339(self) -> String {
        let (_, _, _, h, m, s) = self.parts();
        format!("{}T{h:02}:{m:02}:{s:02}Z", self.date())
    }

    /// The form of RFC 3339 with as many digits after the second as it needs.
    pub fn exact(self) -> String {
        let mut out = self.rfc3339();
        if self.nanos > 0 {
            out.pop();
            let digits = format!("{:09}", self.nanos);
            out += &format!(".{}Z", digits.trim_end_matches('0'));
        }
        out
    }

    /// Reads a date such as 2030-01-31.
    pub fn parse_date(s: &str) -> Option<Time> {
        let b = s.as_bytes();
        if b.len() != 10 || b[4] != b'-' || b[7] != b'-' {
            return None;
        }
        Time::from_parts(digits(&b[..4])?.into(), digits(&b[5..7])?, digits(&b[8..])?, 0, 0, 0)
    }

    /// Reads the form of RFC 3339. The offset is taken into the time.
    pub fn parse(s: &str) -> Option<Time> {
        let b = s.as_bytes();
        if !s.is_ascii() || b.len() < 20 || b[10] != b'T' || b[13] != b':' || b[16] != b':' {
            return None;
        }
        let day = Time::parse_date(&s[..10])?;
        let (h, m, sec) = (digits(&b[11..13])?, digits(&b[14..16])?, digits(&b[17..19])?);
        if h > 23 || m > 59 || sec > 59 {
            return None;
        }
        let mut rest = &s[19..];
        let mut nanos = 0;
        if let Some(r) = rest.strip_prefix('.') {
            let end = r.find(|c: char| !c.is_ascii_digit()).filter(|&n| n > 0)?;
            nanos = format!("{:0<9.9}", &r[..end]).parse().ok()?;
            rest = &r[end..];
        }
        let offset = match rest.as_bytes() {
            b"Z" => 0,
            [sign @ (b'+' | b'-'), h1, h2, b':', m1, m2] => {
                let (h, m) = (digits(&[*h1, *h2])?, digits(&[*m1, *m2])?);
                if h > 23 || m > 59 {
                    return None;
                }
                i64::from(h * 3600 + m * 60) * if *sign == b'-' { -1 } else { 1 }
            }
            _ => return None,
        };
        Some(Time { seconds: day.seconds + i64::from(h * 3600 + m * 60 + sec) - offset, nanos })
    }

    /// Reads the date of an HTTP header, such as `Sun, 06 Nov 1994 08:49:37 GMT`.
    pub fn parse_http(s: &str) -> Option<Time> {
        let b = s.as_bytes();
        if !s.is_ascii() || b.len() != 29 || !s.ends_with(" GMT") || b[19] != b':' || b[22] != b':' {
            return None;
        }
        let month = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"].iter().position(|m| *m == &s[8..11])?;
        Time::from_parts(digits(&b[12..16])?.into(), month as u32 + 1, digits(&b[5..7])?, digits(&b[17..19])?, digits(&b[20..22])?, digits(&b[23..25])?)
    }

    /// Date and time of the day in the time zone of this computer.
    pub fn local(self) -> String {
        // SAFETY: localtime_r writes only into the value that it gets.
        unsafe {
            let at = self.seconds as _; // the name of the type is deprecated for musl
            let mut tm: libc::tm = std::mem::zeroed();
            if libc::localtime_r(&at, &mut tm).is_null() {
                return self.rfc3339();
            }
            format!("{:04}-{:02}-{:02} {:02}:{:02}:{:02}", i64::from(tm.tm_year) + 1900, tm.tm_mon + 1, tm.tm_mday, tm.tm_hour, tm.tm_min, tm.tm_sec)
        }
    }
}

fn digits(b: &[u8]) -> Option<u32> {
    b.iter().try_fold(0u32, |n, c| c.is_ascii_digit().then(|| n * 10 + u32::from(c - b'0')))
}

impl From<SystemTime> for Time {
    fn from(t: SystemTime) -> Time {
        match t.duration_since(UNIX_EPOCH) {
            Ok(d) => Time { seconds: d.as_secs() as i64, nanos: d.subsec_nanos() },
            Err(e) => Time::at(0).add(-(e.duration().min(Duration::from_secs(1 << 32)).as_nanos() as i64)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_ways() {
        for (text, seconds) in
            [("2030-01-02T12:00:00Z", 1_893_585_600), ("1970-01-01T00:00:00Z", 0), ("0001-01-01T00:00:00Z", ZERO), ("2000-02-29T23:59:59Z", 951_868_799), ("1969-12-31T23:59:59Z", -1)]
        {
            let t = Time::parse(text).unwrap();
            assert_eq!((t.seconds, t.rfc3339().as_str()), (seconds, text));
        }
        let t = Time::parse("2030-01-02T12:00:00.250+02:00").unwrap();
        assert_eq!(t.exact(), "2030-01-02T10:00:00.25Z");
        assert_eq!(t.add(-1_000_000_000).add(1_750_000_000).exact(), "2030-01-02T10:00:01Z");
        assert_eq!(Time::parse_http("Sun, 06 Nov 1994 08:49:37 GMT").unwrap().rfc3339(), "1994-11-06T08:49:37Z");
        for bad in ["2030-02-30T00:00:00Z", "2030-01-02", "2030-01-02T24:00:00Z", "2030-01-02T12:00:00", "2030-01-02T12:00:00.Z", "x"] {
            assert_eq!(Time::parse(bad), None, "{bad}");
        }
        assert!(Time::parse_date("2030-01-31").is_some() && Time::parse_date("tomorrow").is_none() && Time::parse_date("2030-1-31").is_none());
    }
}
