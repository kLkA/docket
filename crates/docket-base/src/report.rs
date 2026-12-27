use crate::clean::line;
use crate::json::{record, some, some_list, Value};
use crate::refusal::{refuse, Code, Result};
use std::fmt;

/// Says if an account can do something.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Can {
    Yes,
    /// For some objects. The note says which.
    Partly,
    /// `missing` names what is missing.
    No,
    /// The service does not tell. The note says why.
    Unknown,
}

impl Can {
    pub fn name(self) -> &'static str {
        match self {
            Can::Yes => "yes",
            Can::Partly => "partly",
            Can::No => "no",
            Can::Unknown => "unknown",
        }
    }
}

/// The identity behind a token.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Account {
    pub id: String,
    pub name: String,
    /// For example `user` or `bot`.
    pub kind: String,
    /// The workspace or the address of the service.
    pub site: String,
}

impl Account {
    pub fn to_json(&self) -> Value {
        record([("id", Some((&self.id).into())), ("name", Some((&self.name).into())), ("kind", some(&self.kind)), ("site", Some((&self.site).into()))])
    }
}

impl fmt::Display for Account {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let space = if self.kind.is_empty() { "" } else { " " };
        write!(f, "{} ({}{space}{}) at {}", self.name, self.kind, self.id, self.site)
    }
}

/// One thing a tool does, and if the account can do it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ability {
    pub name: String,
    pub can: Can,
    pub missing: Vec<String>,
    pub note: String,
}

impl Ability {
    pub fn new(name: &str, can: Can) -> Ability {
        Ability { name: name.into(), can, missing: vec![], note: String::new() }
    }

    fn to_json(&self) -> Value {
        record([("name", Some((&self.name).into())), ("can", Some(self.can.name().into())), ("missing", some_list(&self.missing)), ("note", some(&self.note))])
    }
}

/// Answers "who am I and what works" before the work starts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Report {
    pub service: String,
    pub account: Account,
    /// The rights that the service told.
    pub granted: Vec<String>,
    pub abilities: Vec<Ability>,
}

impl Report {
    /// Refuses when one of the named abilities is missing. An unknown or a partial ability passes, because only the real call can answer it.
    pub fn require(&self, names: &[&str]) -> Result<()> {
        for name in names {
            let tried = format!("check the ability {name}");
            let Some(a) = self.abilities.iter().find(|a| a.name == *name) else {
                let known: Vec<_> = self.abilities.iter().map(|a| a.name.as_str()).collect();
                return Err(refuse(Code::InvalidInput, tried, "this tool has no such ability", format!("use one of: {}", known.join(", "))).into());
            };
            if a.can == Can::No {
                let mut r = refuse(Code::MissingPermission, tried, format!("the account {} cannot do it", self.account), "ask for the missing right, then run the check again");
                (r.service, r.missing, r.granted) = (self.service.clone(), a.missing.clone(), self.granted.clone());
                return Err(r.into());
            }
        }
        Ok(())
    }

    pub fn to_json(&self) -> Value {
        record([
            ("service", Some((&self.service).into())),
            ("account", Some(self.account.to_json())),
            ("granted", Some((&self.granted).into())),
            ("abilities", Some(self.abilities.iter().map(Ability::to_json).collect())),
        ])
    }

    /// The report for a person.
    pub fn text(&self) -> String {
        let granted = if self.granted.iter().all(String::is_empty) { "(the service named none)".into() } else { self.granted.join(", ") };
        let mut out = format!("{}: {}\ngranted: {}\n\n", line(&self.service), line(&self.account.to_string()), line(&granted));
        for a in &self.abilities {
            let mut row = format!("  {:<8} {:<12}", a.can.name(), a.name);
            if !a.missing.is_empty() {
                row += &format!(" missing: {}", a.missing.join(", "));
            }
            if !a.note.is_empty() {
                row += &format!(" {}", a.note);
            }
            out += line(&row).trim_end_matches(' ');
            out.push('\n');
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_empty_name_is_no_right() {
        for granted in [vec![], vec![String::new()]] {
            let r = Report { service: "s".into(), account: Account::default(), granted, abilities: vec![] };
            assert!(r.text().contains("granted: (the service named none)"), "{}", r.text());
        }
    }
}
