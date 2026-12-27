//! YAML files of a person: profiles, rules and names of fields.
//!
//! A reader takes a [`Node`] apart with the functions below. They collect what is wrong, so a person sees every error of a file at once.

use crate::text::quote;
use std::collections::HashMap;
use yaml_rust2::parser::{Event, MarkedEventReceiver, Parser};
use yaml_rust2::scanner::{Marker, TScalarStyle};

/// One value of a file with its line.
#[derive(Clone, Debug, PartialEq)]
pub struct Node {
    pub line: usize,
    pub kind: Kind,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    Null,
    /// The text, and if it stands in quotes. Without quotes it can also be a number or `true`.
    Scalar(String, bool),
    List(Vec<Node>),
    /// The keys in their order.
    Map(Vec<(Node, Node)>),
}

/// The errors of one file.
#[derive(Default)]
pub struct Problems(pub Vec<String>);

/// The largest number of values of a file. An alias can stand for a value many times, and a small file must not fill the memory.
const MAX_NODES: usize = 100_000;

#[derive(Default)]
struct Loader {
    documents: Vec<Node>,
    /// The lists and maps that are open: the node, its anchor, and a key that waits for its value.
    open: Vec<(Node, usize, Option<Node>)>,
    anchors: HashMap<usize, Node>,
    count: usize,
}

fn size(n: &Node) -> usize {
    1 + match &n.kind {
        Kind::List(all) => all.iter().map(size).sum(),
        Kind::Map(all) => all.iter().map(|(k, v)| size(k) + size(v)).sum(),
        _ => 0,
    }
}

impl Loader {
    fn put(&mut self, n: Node, anchor: usize) {
        if anchor > 0 {
            self.anchors.insert(anchor, n.clone());
        }
        match self.open.last_mut() {
            None => self.documents.push(n),
            Some((Node { kind: Kind::List(all), .. }, ..)) => all.push(n),
            Some((Node { kind: Kind::Map(all), .. }, _, key)) => match key.take() {
                Some(k) => all.push((k, n)),
                None => *key = Some(n),
            },
            Some(_) => {}
        }
    }
}

impl MarkedEventReceiver for Loader {
    fn on_event(&mut self, event: Event, mark: Marker) {
        if self.count > MAX_NODES {
            return;
        }
        self.count += 1;
        let line = mark.line();
        match event {
            Event::Scalar(text, style, anchor, _) => {
                let plain = style == TScalarStyle::Plain;
                let null = plain && matches!(text.as_str(), "" | "~" | "null" | "Null" | "NULL");
                self.put(Node { line, kind: if null { Kind::Null } else { Kind::Scalar(text, !plain) } }, anchor);
            }
            Event::Alias(anchor) => {
                let n = self.anchors.get(&anchor).cloned().unwrap_or(Node { line, kind: Kind::Null });
                self.count += size(&n);
                if self.count <= MAX_NODES {
                    self.put(n, 0);
                }
            }
            Event::SequenceStart(anchor, _) => self.open.push((Node { line, kind: Kind::List(vec![]) }, anchor, None)),
            Event::MappingStart(anchor, _) => self.open.push((Node { line, kind: Kind::Map(vec![]) }, anchor, None)),
            Event::SequenceEnd | Event::MappingEnd => {
                if let Some((n, anchor, _)) = self.open.pop() {
                    self.put(n, anchor);
                }
            }
            _ => {}
        }
    }
}

/// Reads the documents of a file. An empty file has none. The error is a text for a person.
pub fn documents(raw: &[u8]) -> Result<Vec<Node>, String> {
    let text = std::str::from_utf8(raw).map_err(|_| "yaml: the file is not valid UTF-8".to_string())?;
    let control = |c: char| !matches!(c, '\t' | '\n' | '\r' | ' '..='~' | '\u{85}' | '\u{a0}'..='\u{fefe}' | '\u{ff00}'..='\u{fffd}' | '\u{10000}'..);
    if text.strip_prefix('\u{feff}').unwrap_or(text).contains(control) {
        return Err("yaml: control characters are not allowed".into());
    }
    let mut loader = Loader::default();
    let deep = text.lines().any(|l| l.chars().filter(|c| matches!(c, '[' | '{')).count() > 1000);
    if deep {
        return Err("yaml: the file is too deep".into());
    }
    Parser::new_from_str(text).load(&mut loader, true).map_err(|e| format!("yaml: line {}: {}", e.marker().line(), e.info()))?;
    if loader.count > MAX_NODES {
        return Err("yaml: the file has too many values".into());
    }
    Ok(loader.documents)
}

/// Reads the first document of a file. An empty file gives null.
pub fn first(raw: &[u8]) -> Result<Node, String> {
    Ok(documents(raw)?.into_iter().next().unwrap_or(Node { line: 1, kind: Kind::Null }))
}

impl Problems {
    pub fn add(&mut self, line: usize, text: &str) {
        self.0.push(format!("line {line}: {text}"));
    }

    /// The error for all of them, or nothing.
    pub fn end(self) -> Result<(), String> {
        if self.0.is_empty() {
            return Ok(());
        }
        Err(format!("yaml: unmarshal errors:\n  {}", self.0.join("\n  ")))
    }
}

impl Node {
    fn wrong(&self, into: &str, bad: &mut Problems) {
        let what = match &self.kind {
            Kind::Null => "!!null".into(),
            Kind::List(_) => "!!seq".into(),
            Kind::Map(_) => "!!map".into(),
            Kind::Scalar(s, quoted) => {
                let short: String = if s.chars().count() > 10 { s.chars().take(7).chain("...".chars()).collect() } else { s.clone() };
                format!("{} `{short}`", if *quoted { "!!str" } else { kind_of(s) })
            }
        };
        bad.add(self.line, &format!("cannot unmarshal {what} into {into}"));
    }

    /// The keys of a map with their values. Null gives none. Another kind of value is a problem; `into` is its name in the message.
    pub fn map<'a>(&'a self, into: &str, bad: &mut Problems) -> Vec<(&'a str, &'a Node)> {
        let all = match &self.kind {
            Kind::Null => return vec![],
            Kind::Map(all) => all,
            _ => {
                self.wrong(into, bad);
                return vec![];
            }
        };
        let mut out: Vec<(&str, &Node, usize)> = vec![];
        for (k, v) in all.iter().filter(|(k, _)| !k.is_merge()) {
            let Kind::Scalar(name, _) = &k.kind else {
                k.wrong("string", bad);
                continue;
            };
            match out.iter().find(|(n, ..)| n == name) {
                Some((.., line)) => bad.add(k.line, &format!("mapping key {} already defined at line {line}", quote(name))),
                None => out.push((name, v, k.line)),
            }
        }
        let mut out: Vec<(&str, &Node)> = out.into_iter().map(|(n, v, _)| (n, v)).collect();
        for m in self.merged(bad) {
            for (k, v) in m.map(into, bad) {
                if !out.iter().any(|(n, _)| *n == k) {
                    out.push((k, v));
                }
            }
        }
        out
    }

    /// The maps that the key `<<` adds. A key of the map itself goes before them, and an earlier map goes before a later one.
    fn merged(&self, bad: &mut Problems) -> Vec<&Node> {
        let Kind::Map(all) = &self.kind else { return vec![] };
        let mut out = vec![];
        for (_, v) in all.iter().filter(|(k, _)| k.is_merge()) {
            let maps = if let Kind::List(maps) = &v.kind { &maps[..] } else { std::slice::from_ref(v) };
            if maps.iter().any(|m| !matches!(m.kind, Kind::Map(_))) {
                bad.add(v.line, "map merge requires map or sequence of maps as the value");
                continue;
            }
            out.extend(maps);
        }
        out
    }

    fn is_merge(&self) -> bool {
        matches!(&self.kind, Kind::Scalar(s, false) if s == "<<")
    }

    /// The line of a key, also of one that the key `<<` adds.
    fn line_of(&self, key: &str) -> Option<usize> {
        let Kind::Map(all) = &self.kind else { return None };
        let own = all.iter().find(|(k, _)| matches!(&k.kind, Kind::Scalar(n, _) if n == key)).map(|(k, _)| k.line);
        own.or_else(|| self.merged(&mut Problems::default()).into_iter().find_map(|m| m.line_of(key)))
    }

    /// Notes that a map of the type `of` has no such key.
    pub fn unknown(&self, key: &str, of: &str, bad: &mut Problems) {
        bad.add(self.line_of(key).unwrap_or(self.line), &format!("field {key} not found in type {of}"));
    }

    /// A text. A number and `true` are taken as they are written.
    pub fn text(&self, bad: &mut Problems) -> String {
        match &self.kind {
            Kind::Null => String::new(),
            Kind::Scalar(s, _) => s.clone(),
            _ => {
                self.wrong("string", bad);
                String::new()
            }
        }
    }

    pub fn bool(&self, bad: &mut Problems) -> bool {
        match &self.kind {
            Kind::Null => return false,
            Kind::Scalar(s, false) => match s.as_str() {
                "true" | "True" | "TRUE" | "y" | "Y" | "yes" | "Yes" | "YES" | "on" | "On" | "ON" => return true,
                "false" | "False" | "FALSE" | "n" | "N" | "no" | "No" | "NO" | "off" | "Off" | "OFF" => return false,
                _ => {}
            },
            _ => {}
        }
        self.wrong("bool", bad);
        false
    }

    pub fn texts(&self, bad: &mut Problems) -> Vec<String> {
        match &self.kind {
            Kind::Null => vec![],
            Kind::List(all) => all.iter().map(|n| n.text(bad)).collect(),
            _ => {
                self.wrong("[]string", bad);
                vec![]
            }
        }
    }
}

/// The type of a scalar without quotes.
fn kind_of(s: &str) -> &'static str {
    let number = s.replace('_', "");
    let digits = number.trim_start_matches(['+', '-']);
    let has_radix = |p: &str, r| digits.strip_prefix(p).is_some_and(|d| i128::from_str_radix(d, r).is_ok());
    let float = || digits.starts_with(|c: char| c.is_ascii_digit() || c == '.') && digits.contains(|c: char| c.is_ascii_digit()) && crate::text::parse_number(&number).is_some();
    match s {
        "" | "~" | "null" | "Null" | "NULL" => "!!null",
        "true" | "True" | "TRUE" | "false" | "False" | "FALSE" => "!!bool",
        ".nan" | ".NaN" | ".NAN" | ".inf" | ".Inf" | ".INF" | "+.inf" | "+.Inf" | "+.INF" | "-.inf" | "-.Inf" | "-.INF" => "!!float",
        "<<" => "!!merge",
        _ if number.parse::<i64>().is_ok() || has_radix("0x", 16) || has_radix("0X", 16) || has_radix("0o", 8) || has_radix("0b", 2) => "!!int",
        _ if float() => "!!float",
        _ if is_date(s) => "!!timestamp",
        _ => "!!str",
    }
}

fn is_date(s: &str) -> bool {
    let day = &s[..s.find(['T', 't', ' ']).unwrap_or(s.len())];
    let mut parts = day.split('-');
    let (y, m, d, end) = (parts.next(), parts.next(), parts.next(), parts.next());
    let short = |p: Option<&str>| p.is_some_and(|p| (1..=2).contains(&p.len()) && p.bytes().all(|b| b.is_ascii_digit()));
    y.is_some_and(|y| y.len() == 4 && y.bytes().all(|b| b.is_ascii_digit())) && short(m) && short(d) && end.is_none()
}

/// A number in base 60 or an old word for true and false. Older readers take them for another type.
fn is_old(s: &str) -> bool {
    let sixty = || {
        let mut parts = s.trim_start_matches(['+', '-']).split(':');
        let first = parts.next().is_some_and(|p| p.starts_with(|c: char| c.is_ascii_digit()) && p.bytes().all(|b| b.is_ascii_digit() || b == b'_'));
        let rest: Vec<_> = parts.collect();
        let last = rest.len().saturating_sub(1);
        first
            && !rest.is_empty()
            && rest.iter().enumerate().all(|(n, p)| {
                let p = if n == last { p.split('.').next().unwrap_or("") } else { p };
                matches!(p.as_bytes(), [b'0'..=b'9'] | [b'0'..=b'5', b'0'..=b'9'])
            })
    };
    matches!(s, "y" | "Y" | "yes" | "Yes" | "YES" | "on" | "On" | "ON" | "n" | "N" | "no" | "No" | "NO" | "off" | "Off" | "OFF") || sixty()
}

fn printable(c: char) -> bool {
    matches!(c, ' '..='~' | '\u{a0}'..='\u{d7ff}' | '\u{e000}'..='\u{fefe}' | '\u{ff00}'..='\u{fffd}')
}

/// Writes a text as a value or a key of a file, with quotes only when it needs them.
pub fn scalar(s: &str) -> String {
    let double = || {
        let mut out = String::from("\"");
        for c in s.chars() {
            match c {
                '"' => out += "\\\"",
                '\\' => out += "\\\\",
                '\0' => out += "\\0",
                '\x07' => out += "\\a",
                '\x08' => out += "\\b",
                '\t' => out += "\\t",
                '\n' => out += "\\n",
                '\x0b' => out += "\\v",
                '\x0c' => out += "\\f",
                '\r' => out += "\\r",
                '\x1b' => out += "\\e",
                '\u{85}' => out += "\\N",
                '\u{2028}' => out += "\\L",
                '\u{2029}' => out += "\\P",
                _ if printable(c) => out.push(c),
                _ if c <= '\u{ff}' => out += &format!("\\x{:02X}", c as u32),
                _ if c <= '\u{ffff}' => out += &format!("\\u{:04X}", c as u32),
                _ => out += &format!("\\U{:08X}", c as u32),
            }
        }
        out + "\""
    };
    if kind_of(s) != "!!str" || is_old(s) || s.chars().any(|c| !printable(c) || matches!(c, '\u{2028}' | '\u{2029}')) {
        return double();
    }
    let chars: Vec<char> = s.chars().collect();
    let space = |n: usize| chars.get(n).is_none_or(|c| *c == ' ');
    let sign = s.starts_with("---")
        || s.starts_with("...")
        || chars.iter().enumerate().any(|(n, c)| match c {
            ':' => space(n + 1),
            '?' | '-' if n == 0 => space(1),
            '#' => n == 0 || chars[n - 1] == ' ',
            ',' | '[' | ']' | '{' | '}' | '&' | '*' | '!' | '|' | '>' | '\'' | '"' | '%' | '@' | '`' => n == 0,
            _ => false,
        });
    if sign || s.starts_with(' ') || s.ends_with(' ') {
        return format!("'{}'", s.replace('\'', "''"));
    }
    s.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads() {
        let n = first(b"a: {x: [1, 'two', yes], 3: ~}\nb: &k v\nc: *k\n").unwrap();
        let mut bad = Problems::default();
        let all = n.map("map", &mut bad);
        assert_eq!(all.iter().map(|(k, _)| *k).collect::<Vec<_>>(), ["a", "b", "c"]);
        let inner = all[0].1.map("map", &mut bad);
        assert_eq!((inner[0].1.texts(&mut bad), inner[1].0, inner[1].1.text(&mut bad)), (vec!["1".into(), "two".into(), "yes".into()], "3", String::new()));
        assert_eq!(all[2].1.text(&mut bad), "v");
        assert!(bad.end().is_ok());
        assert_eq!(documents(b"").unwrap(), []);
        assert_eq!(documents(b"a: 1\n---\nb: 2\n").unwrap().len(), 2);
        assert!(documents(b"a: [").is_err() && documents(b"\xff").is_err());
    }

    #[test]
    fn problems() {
        let n = first(b"a: 1\nb: [x]\na: 2\nc: maybe it is not\n").unwrap();
        let mut bad = Problems::default();
        let all = n.map("map", &mut bad);
        all[1].1.text(&mut bad);
        all[2].1.bool(&mut bad);
        n.unknown("c", "docket.X", &mut bad);
        assert_eq!(
            bad.end().unwrap_err(),
            "yaml: unmarshal errors:\n  line 3: mapping key \"a\" already defined at line 1\n  line 2: cannot unmarshal !!seq into string\n  line 4: cannot unmarshal !!str `maybe i...` into bool\n  line 4: field c not found in type docket.X"
        );
    }

    #[test]
    fn a_control_character_is_refused() {
        for bad in ["a: \u{1}", "a: 'x\u{7f}'", "# \u{1b}[1m\na: b", "a: \u{feff}b"] {
            assert_eq!(documents(bad.as_bytes()).unwrap_err(), "yaml: control characters are not allowed");
        }
        assert_eq!(documents("\u{feff}a: \tü😀\r\n".as_bytes()).unwrap().len(), 1);
    }

    #[test]
    fn a_map_adds_another_one() {
        let n = first(b"x: &x {a: 1, b: 2}\ny: &y {b: 3, c: 4}\nz: {<<: [*x, *y], a: 5}\nw: {b: 6, <<: *x}\nv: {'<<': 1}\n").unwrap();
        let mut bad = Problems::default();
        let all = n.map("map", &mut bad);
        let texts = |n: &Node| {
            let mut bad = Problems::default();
            let mut out: Vec<String> = n.map("map", &mut bad).iter().map(|(k, v)| format!("{k}={}", v.text(&mut bad))).collect();
            out.sort();
            out.join(" ")
        };
        assert_eq!([texts(all[2].1), texts(all[3].1), texts(all[4].1)], ["a=5 b=2 c=4", "a=1 b=6", "<<=1"]);
        let n = first(b"a: {<<: 5}").unwrap();
        n.map("map", &mut bad)[0].1.map("map", &mut bad);
        assert!(bad.end().unwrap_err().contains("map merge requires"));
    }

    #[test]
    fn an_alias_cannot_fill_the_memory() {
        let mut text = String::from("a0: &a0 [x, x, x, x, x, x, x, x, x, x]\n");
        for n in 1..12 {
            text += &format!("a{n}: &a{n} [{}]\n", vec![format!("*a{}", n - 1); 10].join(", "));
        }
        assert!(documents(text.as_bytes()).is_err());
    }

    #[test]
    fn writes() {
        for (given, want) in [
            ("work", "work"),
            ("https://a.example:8443/x?y=1#z", "https://a.example:8443/x?y=1#z"),
            ("pass show jira", "pass show jira"),
            ("", "\"\""),
            ("true", "\"true\""),
            ("yes", "\"yes\""),
            ("12", "\"12\""),
            ("1.5", "\"1.5\""),
            ("2030-01-02", "\"2030-01-02\""),
            ("1:20", "\"1:20\""),
            ("~", "\"~\""),
            ("a: b", "'a: b'"),
            ("a #b", "'a #b'"),
            ("it's", "it's"),
            ("'it's'", "'''it''s'''"),
            ("\"x\" y", "'\"x\" y'"),
            (" a", "' a'"),
            ("- a", "'- a'"),
            ("a\tb", "\"a\\tb\""),
            ("grün", "grün"),
            ("😀", "\"\\U0001F600\""),
            ("@x", "'@x'"),
        ] {
            assert_eq!(scalar(given), want);
            assert_eq!(first(scalar(given).as_bytes()).unwrap().text(&mut Problems::default()), given);
        }
    }
}
