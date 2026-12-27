//! The time zone of the server, from the files of the system.

use docket_base::Time;

/// The offsets from UTC, in seconds.
#[derive(Debug, Default)]
pub(crate) struct Zone {
    /// The offset before the first change.
    first: i64,
    /// The time of each change with the offset after it.
    changes: Vec<(i64, i64)>,
    /// For the time after the last change.
    rule: Option<Rule>,
}

/// The form `CET-1CEST,M3.5.0,M10.5.0/3`.
#[derive(Debug)]
struct Rule {
    offset: i64,
    /// Offset, start and end of the summer time.
    summer: Option<(i64, Day, Day)>,
}

/// A day of a year, and the seconds from its start.
#[derive(Debug)]
struct Day {
    form: Form,
    time: i64,
}

#[derive(Debug)]
enum Form {
    /// From 1 to 365. The 29th of February does not count.
    Julian(i64),
    /// From 0 to 365.
    Plain(i64),
    /// Month, week and day of the week. The week 5 is the last one.
    Month(u32, i64, i64),
}

const FOLDERS: [&str; 4] = ["/usr/share/zoneinfo", "/usr/share/lib/zoneinfo", "/usr/lib/locale/TZ", "/etc/zoneinfo"];

impl Zone {
    /// Finds a zone by its name. None means that this computer does not know it.
    pub(crate) fn load(name: &str) -> Option<Zone> {
        if name.is_empty() || name == "UTC" {
            return Some(Zone::default());
        }
        // The name comes from the server, so it must not leave the folder.
        if name.contains("..") || name.starts_with(['/', '\\']) || name.contains('\0') {
            return None;
        }
        FOLDERS.iter().find_map(|f| Zone::parse(&std::fs::read(format!("{f}/{name}")).ok()?))
    }

    /// Reads the format TZif.
    fn parse(raw: &[u8]) -> Option<Zone> {
        let mut r = Bytes(raw);
        let (mut version, mut counts) = r.head()?;
        let mut wide = 4;
        if version >= b'2' {
            let [utc, std, leap, time, kind, chars] = counts;
            r.take(time * 5 + kind * 6 + chars + leap * 8 + std + utc)?;
            (version, counts) = r.head()?;
            wide = 8;
        }
        let [utc, std, leap, time, kind, chars] = counts;
        let times = r.take(time * wide)?;
        let after = r.take(time)?;
        let offsets: Vec<i64> = r.take(kind * 6)?.chunks(6).map(|k| big(&k[..4])).collect();
        r.take(chars + leap * (wide + 4) + std + utc)?;
        let changes = times.chunks(wide).zip(after).map(|(at, k)| Some((big(at), *offsets.get(usize::from(*k))?))).collect::<Option<Vec<_>>>()?;
        let rule = if version >= b'2' { std::str::from_utf8(r.0).ok()?.trim_matches('\n') } else { "" };
        Some(Zone { first: *offsets.first()?, changes, rule: Rule::parse(rule) })
    }

    /// The offset at a time.
    pub(crate) fn offset(&self, at: i64) -> i64 {
        let n = self.changes.partition_point(|(t, _)| *t <= at);
        match &self.rule {
            Some(rule) if n == self.changes.len() => rule.offset(at),
            _ if n == 0 => self.first,
            _ => self.changes[n - 1].1,
        }
    }

    /// The date and the time of the day in this zone, written as if they were UTC.
    pub(crate) fn local(&self, at: i64) -> Time {
        Time::at(at.saturating_add(self.offset(at)))
    }

    /// The time for a date and a time of the day in this zone.
    #[cfg(any(test, feature = "fake"))]
    pub(crate) fn seconds_of(&self, local: Time) -> i64 {
        let near = local.seconds - self.offset(local.seconds);
        local.seconds - self.offset(near)
    }
}

/// A number with its largest byte first, and with a sign.
fn big(raw: &[u8]) -> i64 {
    let start = if raw.first().is_some_and(|b| *b >= 0x80) { -1 } else { 0 };
    raw.iter().fold(start, |n, b| n << 8 | i64::from(*b))
}

struct Bytes<'a>(&'a [u8]);

impl<'a> Bytes<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let (a, b) = self.0.split_at_checked(n)?;
        self.0 = b;
        Some(a)
    }

    /// The version and the six counts of a header.
    fn head(&mut self) -> Option<(u8, [usize; 6])> {
        let h = self.take(44)?;
        let mut counts = [0; 6];
        for (n, c) in counts.iter_mut().enumerate() {
            *c = u32::from_be_bytes(h[20 + n * 4..24 + n * 4].try_into().ok()?) as usize;
        }
        h.starts_with(b"TZif").then_some((h[4], counts))
    }
}

/// Takes the name of a zone from the start of a rule.
fn after_name(s: &str) -> Option<&str> {
    if let Some(quoted) = s.strip_prefix('<') {
        return quoted.split_once('>').map(|(_, rest)| rest);
    }
    let end = s.find(|c: char| !c.is_ascii_alphabetic()).unwrap_or(s.len());
    (end >= 3).then(|| &s[end..])
}

/// Reads hours, minutes and seconds such as `-3:30`.
fn seconds(s: &str) -> Option<i64> {
    let (sign, s) = match s.strip_prefix('-') {
        Some(s) => (-1, s),
        None => (1, s.strip_prefix('+').unwrap_or(s)),
    };
    let mut parts = s.split(':').map(|p| p.parse::<u32>().ok().filter(|n| *n < 168).map(i64::from));
    let hours = parts.next()??;
    let minutes = parts.next().unwrap_or(Some(0))?;
    let rest = parts.next().unwrap_or(Some(0))?;
    Some(sign * (hours * 3600 + minutes * 60 + rest))
}

impl Rule {
    fn parse(s: &str) -> Option<Rule> {
        let rest = after_name(s)?;
        let end = rest.find(|c: char| c == '<' || c.is_ascii_alphabetic()).unwrap_or(rest.len());
        let offset = -seconds(&rest[..end])?; // the rule counts to the west
        if end == rest.len() {
            return Some(Rule { offset, summer: None });
        }
        let mut parts = after_name(&rest[end..])?.split(',');
        let summer = match parts.next()? {
            "" => offset + 3600,
            s => -seconds(s)?,
        };
        let start = Day::parse(parts.next().unwrap_or("M3.2.0"))?;
        let end = Day::parse(parts.next().unwrap_or("M11.1.0"))?;
        Some(Rule { offset, summer: Some((summer, start, end)) })
    }

    fn offset(&self, at: i64) -> i64 {
        let Some((summer, start, end)) = &self.summer else { return self.offset };
        let year = Time::at(at).parts().0;
        let (Some(start), Some(end)) = (start.at(year), end.at(year)) else { return self.offset };
        let (start, end) = (start - self.offset, end - summer);
        // In the south the summer goes over the end of the year.
        let is_summer = if start <= end { (start..end).contains(&at) } else { !(end..start).contains(&at) };
        if is_summer {
            *summer
        } else {
            self.offset
        }
    }
}

impl Day {
    fn parse(s: &str) -> Option<Day> {
        let (day, time) = s.split_once('/').unwrap_or((s, "2"));
        let form = if let Some(d) = day.strip_prefix('M') {
            let mut parts = d.split('.').map(|p| p.parse::<u32>().ok());
            Form::Month(parts.next()??, parts.next()??.into(), parts.next()??.into())
        } else if let Some(d) = day.strip_prefix('J') {
            Form::Julian(d.parse::<u32>().ok()?.into())
        } else {
            Form::Plain(day.parse::<u32>().ok()?.into())
        };
        Some(Day { form, time: seconds(time)? })
    }

    /// The seconds since 1970 of this day in a year, without an offset.
    fn at(&self, year: i64) -> Option<i64> {
        const DAY: i64 = 86400;
        let first = Time::from_parts(year, 1, 1, 0, 0, 0)?.seconds;
        let leap = Time::from_parts(year, 2, 29, 0, 0, 0).is_some();
        let day = match self.form {
            Form::Julian(n) => first + (n - 1 + i64::from(leap && n >= 60)) * DAY,
            Form::Plain(n) => first + n * DAY,
            Form::Month(month, week, weekday) => {
                let start = Time::from_parts(year, month, 1, 0, 0, 0)?.seconds;
                let next = if month == 12 { Time::from_parts(year + 1, 1, 1, 0, 0, 0)? } else { Time::from_parts(year, month + 1, 1, 0, 0, 0)? }.seconds;
                let of_first = (start / DAY + 4).rem_euclid(7); // the first of January 1970 was a Thursday
                let mut day = start + ((weekday - of_first).rem_euclid(7) + (week - 1) * 7) * DAY;
                while day >= next {
                    day -= 7 * DAY;
                }
                day
            }
        };
        Some(day + self.time)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(s: &str) -> i64 {
        Time::parse(s).unwrap().seconds
    }

    #[test]
    fn rules() {
        for (rule, time, offset) in [
            ("CET-1CEST,M3.5.0,M10.5.0/3", "2030-03-31T00:59:59Z", 3600),
            ("CET-1CEST,M3.5.0,M10.5.0/3", "2030-03-31T01:00:00Z", 7200),
            ("CET-1CEST,M3.5.0,M10.5.0/3", "2030-10-27T00:59:59Z", 7200),
            ("CET-1CEST,M3.5.0,M10.5.0/3", "2030-10-27T01:00:00Z", 3600),
            ("NZST-12NZDT,M9.5.0,M4.1.0/3", "2030-01-01T00:00:00Z", 13 * 3600),
            ("NZST-12NZDT,M9.5.0,M4.1.0/3", "2030-07-01T00:00:00Z", 12 * 3600),
            ("EST5EDT", "2030-07-01T00:00:00Z", -4 * 3600),
            ("<-02>2<-01>,M3.5.0/-1,M10.5.0/0", "2030-07-01T00:00:00Z", -3600),
            ("<+0545>-5:45", "2030-07-01T00:00:00Z", 20700),
            ("AAA0BBB,J60,300", "2032-03-01T01:59:59Z", 0),
            ("AAA0BBB,J60,300", "2032-03-01T02:00:00Z", 3600),
        ] {
            assert_eq!(Rule::parse(rule).unwrap().offset(at(time)), offset, "{rule} {time}");
        }
        for bad in ["", "C", "CET", "CET-1CEST,M3", "CET-xx"] {
            assert!(Rule::parse(bad).is_none(), "{bad}");
        }
    }

    #[test]
    fn files_of_the_system() {
        let berlin = Zone::load("Europe/Berlin").unwrap();
        for (time, offset) in [("1975-07-01T00:00:00Z", 3600), ("2010-07-01T00:00:00Z", 7200), ("2024-03-31T01:00:00Z", 7200), ("2024-12-01T00:00:00Z", 3600), ("2060-07-01T00:00:00Z", 7200)] {
            assert_eq!(berlin.offset(at(time)), offset, "{time}");
            assert_eq!(berlin.seconds_of(berlin.local(at(time))), at(time));
        }
        assert_eq!(Zone::load("Asia/Kathmandu").unwrap().offset(at("2030-01-01T00:00:00Z")), 20700);
        assert_eq!(Zone::load("UTC").unwrap().offset(0), 0);
        for bad in ["Europe/Nowhere", "../zoneinfo/Europe/Berlin", "/usr/share/zoneinfo/Europe/Berlin", "Europe", "Europe/Berlin\0"] {
            assert!(Zone::load(bad).is_none(), "{bad}");
        }
    }

    #[test]
    fn a_damaged_file() {
        let raw = std::fs::read("/usr/share/zoneinfo/Europe/Berlin").unwrap();
        for n in [0, 10, 44, 100, raw.len() / 2] {
            assert!(Zone::parse(&raw[..n]).is_none(), "{n}");
        }
    }
}
