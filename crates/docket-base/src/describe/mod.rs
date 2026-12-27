//! How docket describes itself to a host program. A host is a program that shows several tools to a person, such as an editor or a board.

mod icon;

use crate::clean::{clean, line};
use crate::json::{record, some, some_true, Value};
use crate::refusal::{refuse, Code, Error, Result};
use crate::text::quote;
use crate::time::Time;
use crate::url::Url;
use std::collections::BTreeSet;

pub use icon::Icon;

/// The version of the contract. A new minor version only adds fields. Whoever reads an unknown major version stops.
pub const CONTRACT: &str = "1.0";

/// Says if this program can work with a version.
pub fn known(contract: &str) -> bool {
    contract.split('.').next() == CONTRACT.split('.').next()
}

/// What the command `describe` prints. Without `--check` it needs no request to a service and reads no secret.
#[derive(Clone, Debug, Default)]
pub struct Tool {
    pub contract: String,
    /// The name of the program. `title` is the one for a person.
    pub name: String,
    pub title: String,
    pub version: String,
    pub summary: String,
    pub icon: Option<Icon>,
    /// The services that the tool works with.
    pub kinds: Vec<Kind>,
    pub abilities: Vec<Ability>,
    pub dialogs: Vec<Dialog>,
    pub profiles: Vec<Profile>,
}

/// A service, or a kind of service, that a profile can belong to.
#[derive(Clone, Debug)]
pub struct Kind {
    pub id: String,
    pub title: String,
}

/// Something that the tool can do.
#[derive(Clone, Copy, Debug)]
pub struct Ability {
    pub id: &'static str,
    pub title: &'static str,
    /// It changes something in the service.
    pub writes: bool,
}

/// A dialog that the command `dialog` runs.
#[derive(Clone, Copy, Debug)]
pub struct Dialog {
    pub id: &'static str,
    pub title: &'static str,
    /// The dialog is about one profile.
    pub needs_profile: bool,
}

/// The result of the last check of a profile.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum State {
    Connected,
    /// The service did not accept the secret.
    Rejected,
    /// There was no answer.
    Unreachable,
    /// Nobody has checked it yet, or the check failed in another way.
    #[default]
    Unknown,
}

impl State {
    pub fn name(self) -> &'static str {
        match self {
            State::Connected => "connected",
            State::Rejected => "rejected",
            State::Unreachable => "unreachable",
            State::Unknown => "unknown",
        }
    }

    pub fn named(name: &str) -> State {
        [State::Connected, State::Rejected, State::Unreachable].into_iter().find(|s| s.name() == name).unwrap_or_default()
    }

    /// The state for the result of a check.
    pub fn of<T>(result: &Result<T>) -> State {
        match result.as_ref().map_err(Error::code) {
            Ok(_) => State::Connected,
            Err(Some(Code::TokenMissing | Code::TokenExpired | Code::TokenRejected)) => State::Rejected,
            Err(Some(Code::Network | Code::ServiceUnavailable)) => State::Unreachable,
            Err(_) => State::Unknown,
        }
    }
}

/// Where a profile comes from.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Source {
    /// A dialog has made it. A dialog can change it, and the command `logout` removes it.
    #[default]
    Saved,
    /// It comes from variables of the process. Only the person who sets them can change it.
    Environment,
}

/// One login of the tool. It never holds the secret.
#[derive(Clone, Debug, Default)]
pub struct Profile {
    pub name: String,
    pub kind: String,
    pub source: Source,
    pub address: String,
    pub account: String,
    pub state: State,
    /// The cause when the state is not `Connected`.
    pub problem: String,
    /// The time of the last check.
    pub checked: Option<Time>,
    pub default: bool,
}

impl Tool {
    pub fn to_json(&self) -> Value {
        let kind = |k: &Kind| record([("id", Some((&k.id).into())), ("title", Some((&k.title).into()))]);
        let ability = |a: &Ability| record([("id", Some(a.id.into())), ("title", Some(a.title.into())), ("writes", some_true(a.writes))]);
        let dialog = |d: &Dialog| record([("id", Some(d.id.into())), ("title", Some(d.title.into())), ("needs", d.needs_profile.then(|| "profile".into()))]);
        record([
            ("contract", Some((&self.contract).into())),
            ("name", Some((&self.name).into())),
            ("title", Some((&self.title).into())),
            ("version", Some((&self.version).into())),
            ("summary", Some((&self.summary).into())),
            ("icon", self.icon.as_ref().map(Icon::to_json)),
            ("kinds", Some(self.kinds.iter().map(kind).collect())),
            ("abilities", Some(self.abilities.iter().map(ability).collect())),
            ("dialogs", Some(self.dialogs.iter().map(dialog).collect())),
            ("profiles", Some(self.profiles.iter().map(Profile::to_json).collect())),
        ])
    }

    /// The description for a person.
    pub fn text(&self) -> String {
        let mut out = format!("{} {}: {}\n", self.title, self.version, self.summary);
        for d in &self.dialogs {
            out += &format!("  dialog {}: {}\n", d.id, d.title);
        }
        for p in &self.profiles {
            out += &format!("  profile {}: {} at {}, {}\n", p.name, p.kind, p.address, p.state.name());
        }
        clean(&out)
    }

    /// Says what is wrong with a description.
    pub fn check(&self) -> Result<()> {
        let mut c = Checker::default();
        if !known(&self.contract) {
            c.add("contract", format!("{} is not a version that this program knows", quote(&self.contract)));
        }
        c.id("name", &self.name);
        c.line("title", &self.title, MAX_LINE);
        c.line("version", &self.version, MAX_LINE);
        c.line("summary", &self.summary, MAX_TEXT);
        if let Some(Err(e)) = self.icon.as_ref().map(Icon::check) {
            c.add("icon", e);
        }
        c.list("kinds", self.kinds.iter().map(|k| (k.id.as_str(), k.title.as_str())));
        c.list("abilities", self.abilities.iter().map(|a| (a.id, a.title)));
        c.list("dialogs", self.dialogs.iter().map(|d| (d.id, d.title)));
        let mut seen = BTreeSet::new();
        for (i, p) in self.profiles.iter().enumerate() {
            let at = |field: &str| format!("profiles[{i}].{field}");
            if !profile_name(&p.name) {
                c.add(&at("name"), format!("{} must have small letters, digits, _ and -, and 31 characters at most", quote(&p.name)));
            }
            c.once(&at("name"), &mut seen, &p.name);
            if !p.kind.is_empty() && !self.kinds.iter().any(|k| k.id == p.kind) {
                c.add(&at("kind"), format!("{} is not one of the kinds", quote(&p.kind)));
            }
            if !Url::parse(&p.address).is_some_and(|u| u.user.is_none() && u.query.is_none_or(|q| q.is_empty())) {
                c.add(&at("address"), "it is no address, or it can hold a secret".into());
            }
        }
        let standard = self.profiles.iter().filter(|p| p.default).count();
        if standard > 1 {
            c.add("profiles", format!("{standard} of them are the default one"));
        }
        if c.0.is_empty() {
            return Ok(());
        }
        Err(refuse(Code::InvalidInput, "read the description of a tool", c.0.join("; "), "correct the tool, or update it").into())
    }
}

impl Profile {
    fn to_json(&self) -> Value {
        let source = match self.source {
            Source::Saved => "saved",
            Source::Environment => "environment",
        };
        record([
            ("name", Some((&self.name).into())),
            ("kind", some(&self.kind)),
            ("source", Some(source.into())),
            ("address", some(&self.address)),
            ("account", some(&self.account)),
            ("state", Some(self.state.name().into())),
            ("problem", some(&self.problem)),
            ("checked", self.checked.map(|t| t.exact().into())),
            ("default", some_true(self.default)),
        ])
    }
}

fn id_form(v: &str) -> bool {
    let mut letters = v.bytes();
    v.len() <= 64 && letters.next().is_some_and(|b| b.is_ascii_lowercase() || b.is_ascii_digit()) && letters.all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-')
}

/// Says if a text can be the name of a profile: small letters, digits, _ and -, and 31 characters at most.
pub fn profile_name(v: &str) -> bool {
    v.len() <= 31 && id_form(v)
}

/// The largest number of characters of a title, and of a longer text.
const MAX_LINE: usize = 200;
const MAX_TEXT: usize = 1000;

#[derive(Default)]
struct Checker(Vec<String>);

impl Checker {
    fn add(&mut self, at: &str, what: String) {
        self.0.push(format!("{at}: {what}"));
    }

    fn id(&mut self, at: &str, v: &str) {
        if !id_form(v) {
            self.add(at, format!("{} must have small letters, digits, _ and -", quote(v)));
        }
    }

    fn once(&mut self, at: &str, seen: &mut BTreeSet<String>, v: &str) {
        if !seen.insert(v.to_string()) {
            self.add(at, format!("{} is there twice", quote(v)));
        }
    }

    fn line(&mut self, at: &str, v: &str, limit: usize) {
        if v.is_empty() {
            self.add(at, "it is empty".into());
        } else if v.chars().count() > limit {
            self.add(at, format!("it has more than {limit} characters"));
        } else if line(v) != v {
            self.add(at, "it has a new line or a character that nobody can see".into());
        }
    }

    fn list<'a>(&mut self, name: &str, all: impl Iterator<Item = (&'a str, &'a str)>) {
        let mut seen = BTreeSet::new();
        for (i, (id, title)) in all.enumerate() {
            let at = format!("{name}[{i}]");
            self.id(&format!("{at}.id"), id);
            self.line(&format!("{at}.title"), title, MAX_LINE);
            self.once(&format!("{at}.id"), &mut seen, id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tool() -> Tool {
        Tool {
            contract: "1.7".into(),
            name: "notes".into(),
            title: "Notes".into(),
            version: "1.0.0".into(),
            summary: "Keeps notes.".into(),
            icon: Some(Icon::svg(icon::tests::GOOD)),
            kinds: vec![Kind { id: "cloud".into(), title: "Cloud".into() }],
            abilities: vec![Ability { id: "read", title: "Read notes", writes: false }],
            dialogs: vec![Dialog { id: "login", title: "Add profile", needs_profile: false }, Dialog { id: "login-again", title: "Reconnect", needs_profile: true }],
            profiles: vec![Profile { name: "home".into(), kind: "cloud".into(), address: "https://a.example".into(), state: State::Connected, default: true, ..Profile::default() }],
        }
    }

    #[test]
    fn what_is_wrong() {
        tool().check().unwrap();
        type Case = (&'static str, fn(&mut Tool));
        let cases: [Case; 11] = [
            ("contract", |x| x.contract = "2.0".into()),
            ("name", |x| x.name = "My notes".into()),
            ("title", |x| x.title = "a\nb".into()),
            ("summary", |x| x.summary = String::new()),
            ("icon", |x| x.icon = Some(Icon::svg("x"))),
            ("kinds[1].id", |x| x.kinds.push(x.kinds[0].clone())),
            ("abilities[0].title", |x| x.abilities[0].title = ""),
            ("profiles[0].name", |x| x.profiles[0].name = "a".repeat(32)),
            ("profiles[0].kind", |x| x.profiles[0].kind = "x".into()),
            ("profiles[0].address", |x| x.profiles[0].address = "https://me:pw@a.example".into()),
            ("profiles", |x| x.profiles.push(Profile { name: "two".into(), default: true, ..Profile::default() })),
        ];
        for (want, change) in cases {
            let mut x = tool();
            change(&mut x);
            let e = x.check().unwrap_err().to_string();
            assert!(e.contains(&format!("{want}: ")), "{want}: {e}");
        }
    }

    #[test]
    fn states() {
        for (code, want) in [
            (Code::TokenRejected, State::Rejected),
            (Code::TokenMissing, State::Rejected),
            (Code::Network, State::Unreachable),
            (Code::ServiceUnavailable, State::Unreachable),
            (Code::NoAccess, State::Unknown),
        ] {
            assert_eq!(State::of::<()>(&Err(refuse(code, "x", "y", "z").into())), want);
            assert_eq!(State::named(want.name()), want);
        }
        assert_eq!(State::of(&Ok(())), State::Connected);
    }
}
