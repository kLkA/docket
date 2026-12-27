//! Flags of a command line. A flag can stand before, between and after the other arguments, with one or two hyphens.

use docket_base::text::{self, quote};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Kind {
    Bool,
    Text,
    Int,
    /// A time such as 30m.
    Time,
    /// The flag can be repeated.
    Many,
    /// A switch that also takes one of these names. Without a name it takes the first one.
    Names(Vec<&'static str>),
}

#[derive(Clone, Debug)]
pub struct Flag {
    pub name: &'static str,
    pub kind: Kind,
    pub usage: String,
    /// It is shown in the help, and empty shows nothing.
    pub default: &'static str,
}

impl Flag {
    pub fn new(name: &'static str, kind: Kind, usage: impl Into<String>) -> Flag {
        Flag { name, kind, usage: usage.into(), default: "" }
    }

    /// The word for the value in the help.
    pub fn word(&self) -> &'static str {
        match self.kind {
            Kind::Bool | Kind::Names(_) => "",
            Kind::Text => "string",
            Kind::Int => "int",
            Kind::Time => "duration",
            Kind::Many => "value",
        }
    }

    pub fn has_value(&self) -> bool {
        !matches!(self.kind, Kind::Bool | Kind::Names(_))
    }
}

/// The flags by name, as every list shows them.
pub fn sorted(mut flags: Vec<Flag>) -> Vec<Flag> {
    flags.sort_by_key(|f| f.name);
    flags
}

/// The values of one run.
#[derive(Clone, Debug, Default)]
pub struct Values {
    all: BTreeMap<&'static str, Vec<String>>,
    /// The names that the last call of [`Values::parse`] met.
    pub given: BTreeSet<&'static str>,
}

impl Values {
    pub fn get(&self, name: &str) -> &str {
        self.all.get(name).and_then(|v| v.last()).map_or("", |v| v)
    }

    pub fn all(&self, name: &str) -> &[String] {
        self.all.get(name).map_or(&[], |v| v)
    }

    pub fn on(&self, name: &str) -> bool {
        self.get(name) == "true"
    }

    /// Reads the flags up to the first other argument, and returns the rest. The bool says that `--` ended the flags.
    fn leading<'a>(&mut self, flags: &[Flag], mut args: &'a [String]) -> Result<(&'a [String], bool), String> {
        while let Some(arg) = args.first() {
            if arg.len() < 2 || !arg.starts_with('-') {
                break;
            }
            args = &args[1..];
            if arg == "--" {
                return Ok((args, true));
            }
            let name = arg[1..].strip_prefix('-').unwrap_or(&arg[1..]);
            if name.is_empty() || name.starts_with(['-', '=']) {
                return Err(format!("bad flag syntax: {arg}"));
            }
            let (name, mut value) = name.split_once('=').map_or((name, None), |(n, v)| (n, Some(v.to_string())));
            let Some(f) = flags.iter().find(|f| f.name == name) else {
                return Err(format!("flag provided but not defined: -{name}"));
            };
            if !f.has_value() {
                value.get_or_insert_with(|| "true".into());
            } else if value.is_none() {
                let Some(next) = args.first() else {
                    return Err(format!("flag needs an argument: -{name}"));
                };
                value = Some(next.clone());
                args = &args[1..];
            }
            self.set(f, value.unwrap_or_default())?;
        }
        Ok((args, false))
    }

    fn set(&mut self, f: &Flag, given: String) -> Result<(), String> {
        let wrong = |kind: &str, why: &str| Err(format!("invalid {kind} {} for {}{}: {why}", quote(&given), if kind == "value" { "flag -" } else { "-" }, f.name));
        let value = match &f.kind {
            Kind::Bool => match given.as_str() {
                "1" | "t" | "T" | "true" | "TRUE" | "True" => "true".to_string(),
                "0" | "f" | "F" | "false" | "FALSE" | "False" => "false".to_string(),
                _ => return wrong("boolean value", "parse error"),
            },
            Kind::Names(known) => match known.iter().find(|k| **k == given).or(known.first().filter(|_| given == "true")) {
                Some(name) => name.to_string(),
                None => return wrong("boolean value", &format!("the demo accounts are: {}", known.join(", "))),
            },
            Kind::Int if given.parse::<i64>().is_err() => {
                let digits = given.trim_start_matches(['-', '+']);
                let large = !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit());
                return wrong("value", if large { "value out of range" } else { "parse error" });
            }
            Kind::Time if text::parse_duration(&given).is_none() => return wrong("value", "parse error"),
            _ => given,
        };
        self.given.insert(f.name);
        let all = self.all.entry(f.name).or_default();
        if f.kind != Kind::Many {
            all.clear();
        }
        all.push(value);
        Ok(())
    }

    /// Reads only the flags before the first other argument, and returns the rest.
    pub fn first(&mut self, flags: &[Flag], args: &[String]) -> Result<Vec<String>, String> {
        self.given.clear();
        self.leading(flags, args).map(|(rest, _)| rest.to_vec())
    }

    /// Reads every flag, and returns the other arguments. `--` ends the flags.
    pub fn parse(&mut self, flags: &[Flag], mut args: &[String]) -> Result<Vec<String>, String> {
        self.given.clear();
        let mut out = vec![];
        loop {
            let (rest, ended) = self.leading(flags, args)?;
            if ended {
                out.extend_from_slice(rest);
                return Ok(out);
            }
            let Some((next, rest)) = rest.split_first() else {
                return Ok(out);
            };
            out.push(next.clone());
            args = rest;
        }
    }
}

/// A line for each flag: its name, the kind of its value, its text and its default.
pub fn help(flags: &[Flag]) -> String {
    let name = |f: &Flag| format!("--{} {}", f.name, f.word()).trim().to_string();
    let width = flags.iter().map(|f| name(f).len()).max().unwrap_or(0);
    let row = |f: &Flag| {
        let default = if f.default.is_empty() { String::new() } else { format!(" (default {})", f.default) };
        format!("  {:<width$}  {}{default}\n", name(f), f.usage)
    };
    flags.iter().map(row).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn flags() -> Vec<Flag> {
        vec![
            Flag::new("json", Kind::Bool, ""),
            Flag::new("limit", Kind::Int, ""),
            Flag::new("life", Kind::Time, ""),
            Flag::new("label", Kind::Many, ""),
            Flag::new("text", Kind::Text, ""),
            Flag::new("demo", Kind::Names(vec!["full", "reader"]), ""),
        ]
    }

    fn words(line: &str) -> Vec<String> {
        line.split_whitespace().map(String::from).collect()
    }

    #[test]
    fn flags_stand_everywhere() {
        let mut v = Values::default();
        let rest = v.parse(&flags(), &words("a --label x -json b --label=y --text --json --demo c -- --label z")).unwrap();
        assert_eq!(rest, words("a b c --label z"));
        assert_eq!((v.all("label"), v.on("json"), v.get("text"), v.get("demo")), (&words("x y")[..], true, "--json", "full"));
        assert_eq!(v.given.iter().copied().collect::<Vec<_>>(), ["demo", "json", "label", "text"]);
        assert_eq!(v.first(&flags(), &words("--json=false a --limit 3")).unwrap(), words("a --limit 3"));
        assert!(!v.on("json"));
        assert_eq!(v.parse(&flags(), &words("- --demo=reader")).unwrap(), ["-"]);
        assert_eq!(v.get("demo"), "reader");
    }

    #[test]
    fn wrong_flags() {
        for (line, want) in [
            ("--fast", "flag provided but not defined: -fast"),
            ("--text", "flag needs an argument: -text"),
            ("---x", "bad flag syntax: ---x"),
            ("--limit x", "invalid value \"x\" for flag -limit: parse error"),
            ("--limit 99999999999999999999", "invalid value \"99999999999999999999\" for flag -limit: value out of range"),
            ("--life soon", "invalid value \"soon\" for flag -life: parse error"),
            ("--json=x", "invalid boolean value \"x\" for -json: parse error"),
            ("--demo=x", "invalid boolean value \"x\" for -demo: the demo accounts are: full, reader"),
        ] {
            assert_eq!(Values::default().parse(&flags(), &words(line)).unwrap_err(), want);
        }
    }
}
