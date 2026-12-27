//! JSON as docket writes and reads it.
//!
//! The hash of a plan covers its JSON, and a plan can be older than this program, so the form of the text is fixed: the order of the keys,
//! the signs that are written as a code, and the form of a number.

use std::collections::BTreeMap;
use std::fmt::{self, Write};

/// A value. An object keeps the order of its keys; when a key is there twice, the last one counts.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum Value {
    #[default]
    Null,
    Bool(bool),
    /// The text of a number, unchanged.
    Number(String),
    String(String),
    Array(Vec<Value>),
    Object(Vec<(String, Value)>),
    /// JSON that is already a text.
    Raw(String),
}

static NULL: Value = Value::Null;

/// The text is no JSON, or it has another form than the reader expects.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Mismatch(pub String);

impl Mismatch {
    /// A part is missing that the answer of a service always has.
    pub fn lacks(key: &str) -> Mismatch {
        Mismatch(format!("the answer has no {key}, so it {OTHER_FORM}"))
    }

    /// The words of [`Mismatch::lacks`] for a refusal, or `usual` for every other mistake.
    pub fn cause<'a>(&'a self, usual: &'a str) -> &'a str {
        if self.0.ends_with(OTHER_FORM) {
            &self.0
        } else {
            usual
        }
    }
}

const OTHER_FORM: &str = "has another form than docket knows";

impl fmt::Display for Mismatch {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(&self.0)
    }
}

type Read<T> = std::result::Result<T, Mismatch>;

fn other(key: &str, want: &str) -> Mismatch {
    Mismatch(format!("the value of {key} is not {want}"))
}

/// An object whose keys are sorted, as most requests have them.
pub fn map<const N: usize>(pairs: [(&str, Value); N]) -> Value {
    let mut all: Vec<_> = pairs.into_iter().map(|(k, v)| (k.to_string(), v)).collect();
    all.sort_by(|a, b| a.0.cmp(&b.0));
    Value::Object(all)
}

/// An object whose keys keep their order. A pair with None is left out.
pub fn record<const N: usize>(pairs: [(&str, Option<Value>); N]) -> Value {
    Value::Object(pairs.into_iter().filter_map(|(k, v)| Some((k.to_string(), v?))).collect())
}

/// A text for [`record`] that is left out when it is empty.
pub fn some(text: &str) -> Option<Value> {
    (!text.is_empty()).then(|| text.into())
}

/// A list for [`record`] that is left out when it is empty.
pub fn some_list<T: Clone + Into<Value>>(list: &[T]) -> Option<Value> {
    (!list.is_empty()).then(|| list.iter().cloned().map(Into::into).collect())
}

/// A number for [`record`] that is left out when it is zero.
pub fn some_number(n: i64) -> Option<Value> {
    (n != 0).then(|| n.into())
}

/// `true` for [`record`], and nothing for false.
pub fn some_true(b: bool) -> Option<Value> {
    b.then_some(Value::Bool(true))
}

impl Value {
    /// The value of a key, or null.
    pub fn get(&self, key: &str) -> &Value {
        match self {
            Value::Object(all) => all.iter().rev().find(|(k, _)| k == key).map_or(&NULL, |(_, v)| v),
            _ => &NULL,
        }
    }

    /// Changes or adds a key, which is there once after it. The keys of an object of [`map`] stay sorted.
    pub fn set(&mut self, key: &str, value: Value) {
        if let Value::Object(all) = self {
            match all.iter().rposition(|(k, _)| k == key) {
                Some(last) => {
                    all[last].1 = value;
                    let mut n = 0;
                    all.retain(|(k, _)| {
                        n += 1;
                        n > last || k != key
                    });
                }
                None => {
                    let at = all.partition_point(|(k, _)| k.as_str() < key);
                    all.insert(at, (key.to_string(), value));
                }
            }
        }
    }

    pub fn remove(&mut self, key: &str) {
        if let Value::Object(all) = self {
            all.retain(|(k, _)| k != key);
        }
    }

    pub fn is_null(&self) -> bool {
        *self == Value::Null
    }

    pub fn is_object(&self) -> bool {
        matches!(self, Value::Object(_))
    }

    /// The text, or "" for every other value.
    pub fn text(&self) -> &str {
        match self {
            Value::String(s) => s,
            _ => "",
        }
    }

    pub fn list(&self) -> &[Value] {
        match self {
            Value::Array(a) => a,
            _ => &[],
        }
    }

    pub fn members(&self) -> &[(String, Value)] {
        match self {
            Value::Object(o) => o,
            _ => &[],
        }
    }

    pub fn number(&self) -> Option<f64> {
        match self {
            Value::Number(n) => n.parse().ok(),
            _ => None,
        }
    }

    pub fn int(&self) -> Option<i64> {
        match self {
            Value::Number(n) => n.parse().ok(),
            _ => None,
        }
    }

    pub fn bool(&self) -> Option<bool> {
        match self {
            Value::Bool(b) => Some(*b),
            _ => None,
        }
    }

    /// Refuses a value that is neither an object nor null.
    pub fn object(&self) -> Read<&Value> {
        match self {
            Value::Object(_) | Value::Null => Ok(self),
            _ => Err(Mismatch("this is not an object".into())),
        }
    }

    // The functions below read a key of an object. A missing key and null give the empty value, and another type is an error.

    pub fn read_str(&self, key: &str) -> Read<String> {
        match self.object()?.get(key) {
            Value::Null => Ok(String::new()),
            Value::String(s) => Ok(s.clone()),
            _ => Err(other(key, "a text")),
        }
    }

    pub fn read_bool(&self, key: &str) -> Read<bool> {
        match self.object()?.get(key) {
            Value::Null => Ok(false),
            Value::Bool(b) => Ok(*b),
            _ => Err(other(key, "true or false")),
        }
    }

    pub fn read_int(&self, key: &str) -> Read<i64> {
        match self.object()?.get(key) {
            Value::Null => Ok(0),
            v => v.int().ok_or_else(|| other(key, "a whole number")),
        }
    }

    pub fn read_number(&self, key: &str) -> Read<f64> {
        match self.object()?.get(key) {
            Value::Null => Ok(0.0),
            v => v.number().ok_or_else(|| other(key, "a number")),
        }
    }

    pub fn read_list(&self, key: &str) -> Read<&[Value]> {
        match self.object()?.get(key) {
            Value::Null => Ok(&[]),
            Value::Array(a) => Ok(a),
            _ => Err(other(key, "a list")),
        }
    }

    /// A key that must be there. Its value can be null.
    pub fn need(&self, key: &str) -> Read<&Value> {
        self.object()?.members().iter().rev().find(|(k, _)| k == key).map(|(_, v)| v).ok_or_else(|| Mismatch::lacks(key))
    }

    /// A list that must be there. Null is none.
    pub fn need_list(&self, key: &str) -> Read<&[Value]> {
        if self.need(key)?.is_null() {
            return Err(Mismatch::lacks(key));
        }
        self.read_list(key)
    }

    pub fn read_strings(&self, key: &str) -> Read<Vec<String>> {
        self.read_list(key)?
            .iter()
            .map(|v| match v {
                Value::Null => Ok(String::new()),
                Value::String(s) => Ok(s.clone()),
                _ => Err(other(key, "a list of texts")),
            })
            .collect()
    }

    /// An object, or null when it is missing.
    pub fn read_object(&self, key: &str) -> Read<&Value> {
        self.object()?.get(key).object().map_err(|_| other(key, "an object"))
    }

    pub fn read_texts(&self, key: &str) -> Read<BTreeMap<String, String>> {
        let inner = self.read_object(key)?;
        inner.members().iter().map(|(k, _)| Ok((k.clone(), inner.read_str(k)?))).collect()
    }

    /// The text without spaces. The signs `<`, `>` and `&` are written as codes, so the text is safe in a web page.
    pub fn encode(&self) -> String {
        let mut out = String::new();
        self.write(&mut out, true);
        out
    }

    /// The text without spaces, with `<`, `>` and `&` as they are.
    pub fn plain(&self) -> String {
        let mut out = String::new();
        self.write(&mut out, false);
        out
    }

    fn write(&self, out: &mut String, codes: bool) {
        match self {
            Value::Null => out.push_str("null"),
            Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
            Value::Number(n) => out.push_str(n),
            Value::String(s) => write_string(out, s, codes),
            Value::Raw(raw) => compact(out, raw, codes),
            Value::Array(all) => {
                out.push('[');
                for (n, v) in all.iter().enumerate() {
                    if n > 0 {
                        out.push(',');
                    }
                    v.write(out, codes);
                }
                out.push(']');
            }
            Value::Object(all) => {
                out.push('{');
                for (n, (k, v)) in all.iter().enumerate() {
                    if n > 0 {
                        out.push(',');
                    }
                    write_string(out, k, codes);
                    out.push(':');
                    v.write(out, codes);
                }
                out.push('}');
            }
        }
    }

    /// The same value with sorted keys, each key once, and numbers in their shortest form. Two answers that mean the same give the same text.
    pub fn canonical(&self) -> Value {
        match self {
            Value::Array(all) => Value::Array(all.iter().map(Value::canonical).collect()),
            Value::Object(all) => {
                let sorted: BTreeMap<_, _> = all.iter().map(|(k, v)| (k, v)).collect();
                Value::Object(sorted.into_iter().map(|(k, v)| (k.clone(), v.canonical())).collect())
            }
            Value::Number(n) => n.parse().ok().filter(|n: &f64| n.is_finite()).map_or_else(|| self.clone(), Value::from),
            _ => self.clone(),
        }
    }
}

fn write_string(out: &mut String, s: &str, codes: bool) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\x08' => out.push_str("\\b"),
            '\x0c' => out.push_str("\\f"),
            _ if c < ' ' || c == '\u{2028}' || c == '\u{2029}' || codes && matches!(c, '<' | '>' | '&') => code(out, c),
            _ => out.push(c),
        }
    }
    out.push('"');
}

fn code(out: &mut String, c: char) {
    let _ = write!(out, "\\u{:04x}", c as u32);
}

/// Takes the spaces out of a JSON text and leaves the rest as it is.
fn compact(out: &mut String, raw: &str, codes: bool) {
    let (mut inside, mut escaped) = (false, false);
    for c in raw.chars() {
        if codes && matches!(c, '<' | '>' | '&' | '\u{2028}' | '\u{2029}') {
            code(out, c);
            continue;
        }
        if inside {
            inside = escaped || c != '"';
            escaped = c == '\\' && !escaped;
        } else if matches!(c, ' ' | '\n' | '\r' | '\t') {
            continue;
        } else {
            inside = c == '"';
        }
        out.push(c);
    }
}

/// Puts each value of a text without spaces on its own line.
pub fn indent(compact: &str) -> String {
    let mut out = String::with_capacity(compact.len() * 2);
    let (mut depth, mut inside, mut escaped) = (0, false, false);
    let line = |out: &mut String, depth: usize| {
        out.push('\n');
        out.extend(std::iter::repeat_n("  ", depth));
    };
    let mut chars = compact.chars().peekable();
    while let Some(c) = chars.next() {
        if inside {
            inside = escaped || c != '"';
            escaped = c == '\\' && !escaped;
            out.push(c);
            continue;
        }
        match c {
            '{' | '[' => {
                out.push(c);
                if let Some(end) = chars.next_if(|n| matches!(n, '}' | ']')) {
                    out.push(end);
                } else {
                    depth += 1;
                    line(&mut out, depth);
                }
            }
            '}' | ']' => {
                // A text that is no JSON can have more ends than starts.
                depth = depth.saturating_sub(1);
                line(&mut out, depth);
                out.push(c);
            }
            ',' => {
                out.push(c);
                line(&mut out, depth);
            }
            ':' => out.push_str(": "),
            _ => {
                inside = c == '"';
                out.push(c);
            }
        }
    }
    out
}

impl From<&str> for Value {
    fn from(s: &str) -> Value {
        Value::String(s.to_string())
    }
}

impl From<String> for Value {
    fn from(s: String) -> Value {
        Value::String(s)
    }
}

impl From<&String> for Value {
    fn from(s: &String) -> Value {
        Value::String(s.clone())
    }
}

impl From<bool> for Value {
    fn from(b: bool) -> Value {
        Value::Bool(b)
    }
}

impl From<i64> for Value {
    fn from(n: i64) -> Value {
        Value::Number(n.to_string())
    }
}

impl From<i32> for Value {
    fn from(n: i32) -> Value {
        Value::Number(n.to_string())
    }
}

impl From<usize> for Value {
    fn from(n: usize) -> Value {
        Value::Number(n.to_string())
    }
}

impl From<f64> for Value {
    /// A very large and a very small number have an exponent.
    fn from(n: f64) -> Value {
        if !n.is_finite() {
            return Value::Null; // JSON has no word for it
        }
        let size = n.abs();
        if size != 0.0 && !(1e-6..1e21).contains(&size) {
            let text = format!("{n:e}");
            return Value::Number(if size >= 1e21 { text.replace('e', "e+") } else { text });
        }
        Value::Number(crate::text::number(n))
    }
}

impl From<Vec<Value>> for Value {
    fn from(all: Vec<Value>) -> Value {
        Value::Array(all)
    }
}

impl From<&[String]> for Value {
    fn from(all: &[String]) -> Value {
        all.iter().collect()
    }
}

impl From<&Vec<String>> for Value {
    fn from(all: &Vec<String>) -> Value {
        all.iter().collect()
    }
}

impl From<&BTreeMap<String, String>> for Value {
    fn from(all: &BTreeMap<String, String>) -> Value {
        Value::Object(all.iter().map(|(k, v)| (k.clone(), v.into())).collect())
    }
}

impl<T: Into<Value>> From<Option<T>> for Value {
    fn from(v: Option<T>) -> Value {
        v.map_or(Value::Null, Into::into)
    }
}

impl<T: Into<Value>> FromIterator<T> for Value {
    fn from_iter<I: IntoIterator<Item = T>>(all: I) -> Value {
        Value::Array(all.into_iter().map(Into::into).collect())
    }
}

/// Refuses an object with another key than these ones.
pub fn only(v: &Value, keys: &[&str]) -> Read<()> {
    match v.object()?.members().iter().find(|(k, _)| !keys.contains(&k.as_str())) {
        Some((k, _)) => Err(Mismatch(format!("json: unknown field {}", crate::text::quote(k)))),
        None => Ok(()),
    }
}

/// The deepest value that the reader takes.
const DEEP: usize = 500;

struct Reader<'a> {
    text: &'a str,
    at: usize,
}

/// Reads one value.
pub fn parse(text: &str) -> Read<Value> {
    let mut r = Reader { text, at: 0 };
    let v = r.value(0)?;
    r.end()?;
    Ok(v)
}

/// Reads one value from bytes. A byte that is not UTF-8 becomes the sign for an unknown character.
pub fn parse_bytes(raw: &[u8]) -> Read<Value> {
    parse(&String::from_utf8_lossy(raw))
}

/// The keys of an object with the text of each value as it stands there.
pub fn raw_members(text: &str) -> Read<Vec<(String, &str)>> {
    let mut r = Reader { text, at: 0 };
    let mut out = Vec::new();
    r.space();
    if r.peek() != Some(b'{') {
        return Err(r.bad());
    }
    r.object(&mut |r, key| {
        r.space();
        let start = r.at;
        r.value(1)?;
        out.push((key, &r.text[start..r.at]));
        Ok(())
    })?;
    r.end()?;
    Ok(out)
}

impl Reader<'_> {
    fn bad(&self) -> Mismatch {
        match self.text[self.at.min(self.text.len())..].chars().next() {
            Some(c) => Mismatch(format!("this is no JSON: {} at byte {} is not expected", crate::text::quote(&c.to_string()), self.at + 1)),
            None => Mismatch("this is no JSON: it ends too early".into()),
        }
    }

    fn peek(&self) -> Option<u8> {
        self.text.as_bytes().get(self.at).copied()
    }

    fn space(&mut self) {
        while matches!(self.peek(), Some(b' ' | b'\n' | b'\r' | b'\t')) {
            self.at += 1;
        }
    }

    fn end(&mut self) -> Read<()> {
        self.space();
        if self.at < self.text.len() {
            return Err(Mismatch("there is more than one value".into()));
        }
        Ok(())
    }

    fn take(&mut self, word: &str, v: Value) -> Read<Value> {
        if !self.text[self.at..].starts_with(word) {
            return Err(self.bad());
        }
        self.at += word.len();
        Ok(v)
    }

    fn value(&mut self, depth: usize) -> Read<Value> {
        if depth > DEEP {
            return Err(Mismatch("the JSON is too deep".into()));
        }
        self.space();
        match self.peek() {
            Some(b'n') => self.take("null", Value::Null),
            Some(b't') => self.take("true", Value::Bool(true)),
            Some(b'f') => self.take("false", Value::Bool(false)),
            Some(b'"') => Ok(Value::String(self.string()?)),
            Some(b'-' | b'0'..=b'9') => self.number(),
            Some(b'[') => {
                self.at += 1;
                let mut out = Vec::new();
                self.space();
                if self.peek() == Some(b']') {
                    self.at += 1;
                    return Ok(Value::Array(out));
                }
                loop {
                    out.push(self.value(depth + 1)?);
                    if self.more(b']')? {
                        return Ok(Value::Array(out));
                    }
                }
            }
            Some(b'{') => {
                let mut out = Vec::new();
                self.object(&mut |r, key| {
                    out.push((key, r.value(depth + 1)?));
                    Ok(())
                })?;
                Ok(Value::Object(out))
            }
            _ => Err(self.bad()),
        }
    }

    /// Reads a comma or the end. It says if this was the end.
    fn more(&mut self, end: u8) -> Read<bool> {
        self.space();
        match self.peek() {
            Some(b',') => self.at += 1,
            Some(c) if c == end => {
                self.at += 1;
                return Ok(true);
            }
            _ => return Err(self.bad()),
        }
        Ok(false)
    }

    fn object(&mut self, each: &mut dyn FnMut(&mut Self, String) -> Read<()>) -> Read<()> {
        self.at += 1;
        self.space();
        if self.peek() == Some(b'}') {
            self.at += 1;
            return Ok(());
        }
        loop {
            self.space();
            if self.peek() != Some(b'"') {
                return Err(self.bad());
            }
            let key = self.string()?;
            self.space();
            if self.peek() != Some(b':') {
                return Err(self.bad());
            }
            self.at += 1;
            each(self, key)?;
            if self.more(b'}')? {
                return Ok(());
            }
        }
    }

    fn number(&mut self) -> Read<Value> {
        let start = self.at;
        if self.peek() == Some(b'-') {
            self.at += 1;
        }
        let digits = |r: &mut Self| -> Read<()> {
            let from = r.at;
            while matches!(r.peek(), Some(b'0'..=b'9')) {
                r.at += 1;
            }
            if r.at == from {
                Err(r.bad())
            } else {
                Ok(())
            }
        };
        if self.peek() == Some(b'0') {
            self.at += 1;
        } else {
            digits(self)?;
        }
        if self.peek() == Some(b'.') {
            self.at += 1;
            digits(self)?;
        }
        if matches!(self.peek(), Some(b'e' | b'E')) {
            self.at += 1;
            if matches!(self.peek(), Some(b'+' | b'-')) {
                self.at += 1;
            }
            digits(self)?;
        }
        Ok(Value::Number(self.text[start..self.at].to_string()))
    }

    fn hex(&mut self) -> Read<u32> {
        let code = self.text.get(self.at..self.at + 4).filter(|h| h.bytes().all(|b| b.is_ascii_hexdigit())).and_then(|h| u32::from_str_radix(h, 16).ok());
        let code = code.ok_or_else(|| self.bad())?;
        self.at += 4;
        Ok(code)
    }

    fn string(&mut self) -> Read<String> {
        self.at += 1;
        let mut out = String::new();
        loop {
            let rest = &self.text[self.at..];
            let end = rest.find(|c: char| c == '"' || c == '\\' || c < ' ').ok_or_else(|| Mismatch("this is no JSON: it ends too early".into()))?;
            out.push_str(&rest[..end]);
            self.at += end;
            match self.peek() {
                Some(b'"') => {
                    self.at += 1;
                    return Ok(out);
                }
                Some(b'\\') => self.at += 1,
                _ => return Err(self.bad()),
            }
            let c = self.peek().ok_or_else(|| self.bad())?;
            let plain = match c {
                b'"' | b'\\' | b'/' => c as char,
                b'b' => '\x08',
                b'f' => '\x0c',
                b'n' => '\n',
                b'r' => '\r',
                b't' => '\t',
                b'u' => {
                    self.at += 1;
                    let first = self.hex()?;
                    let mut found = char::from_u32(first);
                    if (0xd800..0xdc00).contains(&first) && self.text[self.at..].starts_with("\\u") {
                        let before = self.at;
                        self.at += 2;
                        let second = self.hex()?;
                        if (0xdc00..0xe000).contains(&second) {
                            found = char::from_u32(0x10000 + ((first - 0xd800) << 10) + (second - 0xdc00));
                        } else {
                            self.at = before;
                        }
                    }
                    out.push(found.unwrap_or('\u{fffd}'));
                    continue;
                }
                _ => return Err(self.bad()),
            };
            out.push(plain);
            self.at += 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_ways() {
        for text in [r#"{"b":1,"a":[true,null,"x\n\"\\ é"],"c":{}}"#, r#""\u003ca href\u003e \u0026 \u2028 \u0001\b\f""#, "[-0.5,1e5,[],{}]"] {
            assert_eq!(parse(text).unwrap().encode(), text);
        }
        assert_eq!(parse("\"<&>\"").unwrap().plain(), "\"<&>\"");
        assert_eq!(parse(r#""\ud83d\ude00 \ud83d x \u00e9""#).unwrap().text(), "😀 \u{fffd} x é");
        for bad in ["", "{", "[1,]", "{\"a\"}", "01", "1.", "\"\n\"", "tru", "1 2", "\"\\x\"", "\"\\u12\"", "{a:1}", "-"] {
            assert!(parse(bad).is_err(), "{bad}");
        }
        assert!(parse(&"[".repeat(100_000)).is_err());
    }

    #[test]
    fn lines() {
        let v = parse(r#"{"a":[],"b":{},"c":[1,{"d":"x: [y], z"}]}"#).unwrap();
        assert_eq!(indent(&v.plain()), "{\n  \"a\": [],\n  \"b\": {},\n  \"c\": [\n    1,\n    {\n      \"d\": \"x: [y], z\"\n    }\n  ]\n}");
    }

    #[test]
    fn raw_stays() {
        let raw = "{ \"a\" : \"x \\u00e9 <\" ,\n \"b\" : 1.50 }";
        assert_eq!(Value::Raw(raw.into()).encode(), "{\"a\":\"x \\u00e9 \\u003c\",\"b\":1.50}");
        assert_eq!(raw_members(raw).unwrap()[1], ("b".to_string(), "1.50"));
    }

    #[test]
    fn a_key_that_is_there_twice() {
        let mut v = parse(r#"{"a":1,"b":2,"a":3}"#).unwrap();
        assert_eq!(v.get("a").int(), Some(3));
        v.set("a", 4.into());
        assert_eq!((v.get("a").int(), v.encode().as_str()), (Some(4), r#"{"b":2,"a":4}"#));
    }

    #[test]
    fn a_text_with_too_many_ends() {
        assert_eq!(indent("[1]]"), "[\n  1\n]\n]");
    }

    #[test]
    fn a_number_without_end() {
        assert_eq!(parse("[1e999,-1e999,1e2]").unwrap().canonical().encode(), "[1e999,-1e999,100]");
        assert_eq!(Value::from(f64::INFINITY).encode(), "null");
    }

    #[test]
    fn canonical() {
        assert_eq!(parse(r#"{"b":1.0,"a":1e-7,"b":2.50,"c":1e21}"#).unwrap().canonical().encode(), r#"{"a":1e-7,"b":2.5,"c":1e+21}"#);
    }

    #[test]
    fn typed() {
        let v = parse(r#"{"s":"x","n":null,"i":3,"f":1.5}"#).unwrap();
        assert_eq!((v.read_str("s"), v.read_str("n"), v.read_str("none")), (Ok("x".into()), Ok("".into()), Ok("".into())));
        assert!(v.read_str("i").is_err() && v.read_int("f").is_err() && parse("[]").unwrap().read_str("x").is_err());
    }
}
