//! Names for the free pairs of a task.

use crate::refuse;
use crate::write::FIELDS;
use docket_base::json::{record, Value};
use docket_base::yaml::{documents, Problems};
use docket_base::{hash, Code, Error, Result};
use std::collections::BTreeMap;

/// Gives names and types to the free pairs of a task. Kanboard calls them metadata. It keeps them as text, does not check them, and does
/// not show them on its own pages.
pub type Pairs = BTreeMap<String, Pair>;

/// One of them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Pair {
    /// The name in Kanboard.
    pub key: String,
    /// It is text, number or date. docket checks it before a write.
    pub kind: String,
}

/// Reads a file with the names of pairs.
pub fn load_pairs(file: &str) -> Result<Pairs> {
    let tried = format!("read the file {file}");
    let raw = std::fs::read(file).map_err(|_| refuse(Code::InvalidInput, &tried, "the file cannot be read", "check the path"))?;
    parse_pairs(&raw).map_err(|e| e.map(|r| r.tried = tried))
}

fn bad(cause: impl Into<String>) -> Error {
    refuse(Code::InvalidInput, "read the names of the pairs", cause, "correct the file with the pairs").into()
}

/// Reads the names of pairs in YAML, one line for each:
///
/// ```yaml
/// estimate: {key: estimate, type: number}
/// ```
pub fn parse_pairs(raw: &[u8]) -> Result<Pairs> {
    let mut out = Pairs::new();
    let mut wrong = Problems::default();
    if let Some(first) = documents(raw).map_err(bad)?.first() {
        for (name, node) in first.map("kanboard.Pairs", &mut wrong) {
            let mut p = Pair::default();
            for (k, v) in node.map("kanboard.Pair", &mut wrong) {
                match k {
                    "key" => p.key = v.text(&mut wrong),
                    "type" => p.kind = v.text(&mut wrong),
                    _ => v.unknown(k, "kanboard.Pair", &mut wrong),
                }
            }
            out.insert(name.into(), p);
        }
    }
    wrong.end().map_err(bad)?;
    check(&out)?;
    Ok(out)
}

pub(crate) fn check(pairs: &Pairs) -> Result<()> {
    let mut keys = BTreeMap::new();
    for (name, p) in pairs {
        if matches!(name.as_str(), "labels" | "status" | "type" | "created" | "updated" | "reporter") || FIELDS.iter().any(|f| f.name == name) {
            return Err(bad(format!("the pair {name} has the name of a standard field")));
        }
        if p.key.is_empty() {
            return Err(bad(format!("the pair {name} needs a key")));
        }
        if let Some(other) = keys.insert(&p.key, name) {
            return Err(bad(format!("the pairs {other} and {name} have the same key")));
        }
        if !matches!(p.kind.as_str(), "text" | "number" | "date") {
            return Err(bad(format!("the type of the pair {name} must be text, number or date")));
        }
    }
    Ok(())
}

/// A short text that changes with the pairs. A plan keeps it, so its form stays.
pub(crate) fn version(pairs: &Pairs) -> String {
    if pairs.is_empty() {
        return String::new();
    }
    let all = pairs.iter().map(|(name, p)| (name.clone(), record([("Key", Some((&p.key).into())), ("Type", Some((&p.kind).into()))]))).collect();
    hash::brief(Value::Object(all).encode().as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pairs(all: &[(&str, &str, &str)]) -> Pairs {
        all.iter().map(|(name, key, kind)| (name.to_string(), Pair { key: key.to_string(), kind: kind.to_string() })).collect()
    }

    #[test]
    fn checks() {
        assert!(check(&pairs(&[("estimate", "est", "number"), ("site", "site", "text")])).is_ok());
        for (bad, cause) in [
            (pairs(&[("title", "a", "text")]), "the pair title has the name of a standard field"),
            (pairs(&[("a", "", "text")]), "the pair a needs a key"),
            (pairs(&[("a", "x", "person")]), "the type of the pair a must be text, number or date"),
            (pairs(&[("a", "x", "text"), ("b", "x", "text")]), "the pairs a and b have the same key"),
        ] {
            let e = check(&bad).unwrap_err();
            assert_eq!((e.code(), e.cause()), (Some(Code::InvalidInput), cause));
        }
    }

    #[test]
    fn version_is_short_and_fixed() {
        assert_eq!(version(&Pairs::new()), "");
        let v = version(&pairs(&[("estimate", "est", "number")]));
        assert_eq!(v, "d52a178afded");
        assert_ne!(v, version(&pairs(&[("estimate", "est", "text")])));
    }
}
