//! What a project and a custom field are.

use crate::issue::{dash, Person};
use docket_base::clean;
use docket_base::json::{record, some, some_list, some_true, Value as Json};
use docket_base::text::or;

/// What an account may do in a project. Each one includes the ones before it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Access {
    /// The service does not say it.
    #[default]
    Unknown,
    Read,
    /// Create and change issues.
    Write,
    /// Change the project itself.
    Admin,
}

impl Access {
    /// The name, or "" for an unknown one.
    pub fn name(self) -> &'static str {
        match self {
            Access::Unknown => "",
            Access::Read => "read",
            Access::Write => "write",
            Access::Admin => "admin",
        }
    }
}

/// One project.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Project {
    pub key: String,
    pub link: String,
    pub title: String,
    pub access: Access,
    pub archived: bool,
    pub owner: Option<Person>,
    pub description: String,
    /// The statuses that an issue can have there.
    pub statuses: Vec<String>,
    /// The other properties, in the words of the service.
    pub details: Vec<Detail>,
}

/// One property of a project.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Detail {
    pub name: String,
    pub value: String,
}

impl Detail {
    pub fn new(name: impl Into<String>, value: impl Into<String>) -> Detail {
        Detail { name: name.into(), value: value.into() }
    }
}

impl From<Detail> for Json {
    fn from(d: Detail) -> Json {
        record([("name", Some(d.name.into())), ("value", Some(d.value.into()))])
    }
}

impl Project {
    pub fn to_json(&self) -> Json {
        record([
            ("key", Some((&self.key).into())),
            ("link", Some((&self.link).into())),
            ("title", Some((&self.title).into())),
            ("access", some(self.access.name())),
            ("archived", some_true(self.archived)),
            ("owner", self.owner.as_ref().map(Person::to_json)),
            ("description", some(&self.description)),
            ("statuses", some_list(&self.statuses)),
            ("details", some_list(&self.details)),
        ])
    }

    /// The project for a person.
    pub fn text(&self) -> String {
        let mut out = format!("{}: {}\n{}\n  this account may: {}\n", self.key, self.title, self.link, or(self.access.name(), "unknown"));
        if self.archived {
            out += "  archived, so nothing in it can change\n";
        }
        if let Some(p) = &self.owner {
            out += &format!("  owner: {}\n", p.item());
        }
        for d in &self.details {
            out += &format!("  {}: {}\n", d.name, dash(&d.value).replace('\n', "\n    "));
        }
        if !self.statuses.is_empty() {
            out += &format!("  statuses: {}\n", self.statuses.join(", "));
        }
        if !self.description.is_empty() {
            out += &format!("\n{}\n", self.description);
        }
        clean(&out)
    }
}

/// A list of projects.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Projects {
    pub projects: Vec<Project>,
    /// There are more projects than the module reads.
    pub more: bool,
}

impl Projects {
    pub fn to_json(&self) -> Json {
        record([("projects", Some(self.projects.iter().map(Project::to_json).collect())), ("more", Some(self.more.into()))])
    }

    /// The projects for a person, one line for each.
    pub fn text(&self) -> String {
        let mut out = String::new();
        for p in &self.projects {
            let archived = if p.archived { ", archived" } else { "" };
            out += &format!("{}  [{}{archived}]  {}\n", p.key, or(p.access.name(), "unknown"), p.title);
        }
        if self.projects.is_empty() {
            out += "no projects\n";
        }
        if self.more {
            out += "(there are more projects)\n";
        }
        clean(&out)
    }
}

/// A field that somebody added to the service.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CustomField {
    pub id: String,
    pub title: String,
    /// The name of a [`crate::Kind`], or the word of the service for another type.
    pub kind: String,
    pub many: bool,
    /// The name in the fields of [`crate::Info`], or empty when the field has none yet.
    pub name: String,
}

/// A list of fields.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CustomFields {
    pub fields: Vec<CustomField>,
    /// There are more fields than the module reads.
    pub more: bool,
}

impl CustomFields {
    pub fn to_json(&self) -> Json {
        let field =
            |f: &CustomField| record([("id", Some((&f.id).into())), ("title", Some((&f.title).into())), ("type", Some((&f.kind).into())), ("many", some_true(f.many)), ("name", some(&f.name))]);
        record([("fields", Some(self.fields.iter().map(field).collect())), ("more", some_true(self.more))])
    }

    /// The fields for a person, one line for each.
    pub fn text(&self) -> String {
        let mut out = String::new();
        for f in &self.fields {
            out += &format!("{}  {}  [{}{}]", f.id, f.title, f.kind, if f.many { ", several values" } else { "" });
            if !f.name.is_empty() {
                out += &format!("  {}", f.name);
            }
            out.push('\n');
        }
        if self.fields.is_empty() {
            out += "no custom fields\n";
        }
        if self.more {
            out += "(there are more fields)\n";
        }
        clean(&out)
    }
}
