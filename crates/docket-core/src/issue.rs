//! What an issue is.

use crate::service::{Fields, Move, Need, People};
use docket_base::clean;
use docket_base::json::{record, some, some_list, some_true, Value as Json};
use docket_base::text::{lower, or, quote};
use std::fmt;

/// An account of a person.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Person {
    pub id: String,
    pub name: String,
    /// It is set only when the person shows it.
    pub email: String,
}

/// One part of a value.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Item {
    /// It is there for a person.
    pub id: String,
    pub text: String,
}

impl fmt::Display for Item {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        if self.id.is_empty() {
            f.write_str(&self.text)
        } else {
            write!(f, "{} ({})", self.text, self.id)
        }
    }
}

/// The value of a field: no item when it is empty, one, or several.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Value(pub Vec<Item>);

impl fmt::Display for Value {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(&self.0.iter().map(Item::to_string).collect::<Vec<_>>().join(", "))
    }
}

impl Value {
    /// A value with one text. An empty text gives an empty value.
    pub fn text(text: impl Into<String>) -> Value {
        Value::texts([text.into()])
    }

    /// A value with these texts. An empty text is left out.
    pub fn texts<T: Into<String>>(texts: impl IntoIterator<Item = T>) -> Value {
        Value(texts.into_iter().map(Into::into).filter(|t| !t.is_empty()).map(|text| Item { id: String::new(), text }).collect())
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Compares two values without their order. A person is the same with another name. With `fold` the case of letters does not count.
    pub(crate) fn same(&self, other: &Value, fold: bool) -> bool {
        let keys = |v: &Value| {
            let mut out: Vec<String> = v.0.iter().map(|i| or(&i.id, &i.text).replace("\r\n", "\n").trim().to_string()).map(|k| if fold { lower(&k) } else { k }).collect();
            out.sort();
            out
        };
        keys(self) == keys(other)
    }

    pub(crate) fn to_json(&self) -> Json {
        self.0.iter().map(|i| record([("id", some(&i.id)), ("text", Some((&i.text).into()))])).collect()
    }
}

/// One issue.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Issue {
    pub key: String,
    pub link: String,
    pub title: String,
    /// The type, or empty for a service without types.
    pub kind: String,
    pub status: String,
    pub labels: Vec<String>,
    pub created: String,
    pub updated: String,
    /// The person who asked for the issue, or None when the service names nobody.
    pub reporter: Option<Person>,
    /// It is empty in the result of a search.
    pub description: String,
    /// The other fields by name. An empty field has no items.
    pub fields: Fields,
    /// The names of the fields that are null in JSON when they are empty. Every other empty field is an empty list.
    pub nulls: Vec<String>,
    /// The moves that the service offers to this account now. Only the client fills them.
    pub moves: Vec<Move>,
    pub links: Vec<Link>,
    /// Only the client fills them.
    pub comments: Vec<Comment>,
    /// The issue has more comments than the module reads. The oldest ones are missing then.
    pub more_comments: bool,
}

/// A link to another issue, as this issue sees it: "blocks" DEMO-2, or "is blocked by" DEMO-2.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Link {
    pub relation: String,
    pub key: String,
    pub title: String,
    pub status: String,
}

/// One comment.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Comment {
    pub id: String,
    pub link: String,
    pub author: String,
    pub author_id: String,
    pub created: String,
    /// Names who may see the comment, when not everybody who sees the issue may.
    pub audience: String,
    pub body: String,
}

pub(crate) fn dash(s: &str) -> &str {
    or(s, "-")
}

impl Issue {
    /// A field by its name, also title, description, status, labels, type, created, updated and reporter.
    pub fn value(&self, field: &str) -> Value {
        match field {
            "title" => return Value::text(&self.title),
            "description" => return Value::text(&self.description),
            "status" => return Value::text(&self.status),
            "labels" => return Value::texts(&self.labels),
            _ => {}
        }
        // A module can use the names below for fields of its own.
        if let Some(v) = self.fields.get(field) {
            return v.clone();
        }
        match field {
            "type" => Value::text(&self.kind),
            "created" => Value::text(&self.created),
            "updated" => Value::text(&self.updated),
            "reporter" => Value(self.reporter.iter().map(Person::item).collect()),
            _ => Value::default(),
        }
    }

    /// How this issue is linked to another one.
    pub(crate) fn relations(&self, key: &str) -> Vec<String> {
        let mut out: Vec<String> = self.links.iter().filter(|l| l.key == key).map(|l| l.relation.clone()).collect();
        out.sort();
        out
    }

    pub fn to_json(&self) -> Json {
        let value = |k: &String, v: &Value| if v.is_empty() && self.nulls.contains(k) { Json::Null } else { v.to_json() };
        let fields = Json::Object(self.fields.iter().map(|(k, v)| (k.clone(), value(k, v))).collect());
        record([
            ("key", Some((&self.key).into())),
            ("link", Some((&self.link).into())),
            ("title", Some((&self.title).into())),
            ("type", some(&self.kind)),
            ("status", Some((&self.status).into())),
            ("labels", Some((&self.labels).into())),
            ("created", some(&self.created)),
            ("updated", some(&self.updated)),
            ("reporter", self.reporter.as_ref().map(Person::to_json)),
            ("description", some(&self.description)),
            ("fields", (!self.fields.is_empty()).then_some(fields)),
            ("moves", some_list(&self.moves)),
            ("links", some_list(&self.links)),
            ("comments", some_list(&self.comments)),
            ("more_comments", some_true(self.more_comments)),
        ])
    }

    /// The issue for a person.
    pub fn text(&self) -> String {
        let mut out = format!("{}: {}\n{}\n", self.key, self.title, self.link);
        out += &format!("  {}, status {}, updated {}\n", dash(&self.kind), self.status, dash(&self.updated));
        if self.reporter.is_some() || !self.created.is_empty() {
            out += &format!("  reporter: {}, created {}\n", dash(&self.value("reporter").to_string()), dash(&self.created));
        }
        out += &format!("  labels: {}\n", dash(&self.labels.join(", ")));
        for (k, v) in &self.fields {
            out += &format!("  {k}: {}\n", dash(&v.to_string()).replace('\n', "\n    "));
        }
        for m in &self.moves {
            out += &format!("  can move to {} ({}, id {})", quote(&m.to), quote(&m.name), m.id);
            if !m.needs.is_empty() {
                out += &format!(", needs {}", m.needs.iter().map(|n| n.label.as_str()).collect::<Vec<_>>().join(", "));
            }
            out.push('\n');
        }
        for l in &self.links {
            out += &format!("  {} {} [{}] {}\n", l.relation, l.key, dash(&l.status), l.title);
        }
        if !self.description.is_empty() {
            out += &format!("\n{}\n", self.description);
        }
        for c in &self.comments {
            out += &format!("\n--- {}, {}, id {}\n{}\n", c.author, c.created, c.id, c.body);
        }
        if self.more_comments {
            out += "\n(the issue has more comments; the older comments are missing here)\n";
        }
        clean(&out)
    }
}

impl From<Move> for Json {
    fn from(m: Move) -> Json {
        record([("id", Some(m.id.into())), ("name", Some(m.name.into())), ("to", Some(m.to.into())), ("done", some_true(m.done)), ("takes", some_list(&m.takes)), ("needs", some_list(&m.needs))])
    }
}

impl From<Need> for Json {
    fn from(n: Need) -> Json {
        record([("name", some(&n.name)), ("label", Some(n.label.into()))])
    }
}

impl From<Link> for Json {
    fn from(l: Link) -> Json {
        record([("relation", Some(l.relation.into())), ("key", Some(l.key.into())), ("title", some(&l.title)), ("status", some(&l.status))])
    }
}

impl From<Comment> for Json {
    fn from(c: Comment) -> Json {
        record([
            ("id", Some(c.id.into())),
            ("link", some(&c.link)),
            ("author", Some(c.author.into())),
            ("author_id", some(&c.author_id)),
            ("created", Some(c.created.into())),
            ("audience", some(&c.audience)),
            ("body", Some(c.body.into())),
        ])
    }
}

impl Person {
    pub fn to_json(&self) -> Json {
        record([("id", Some((&self.id).into())), ("name", Some((&self.name).into())), ("email", some(&self.email))])
    }

    /// The person in one line.
    pub fn text(&self) -> String {
        clean(format!("{}  {}  {}", self.id, self.name, self.email).trim_end_matches(' ')) + "\n"
    }
}

impl People {
    pub fn to_json(&self) -> Json {
        record([("people", Some(self.people.iter().map(Person::to_json).collect())), ("notes", some_list(&self.notes))])
    }

    /// The people for a person, one line for each.
    pub fn text(&self) -> String {
        let mut out: String = self.people.iter().map(Person::text).collect();
        if self.people.is_empty() {
            out += "nobody\n";
        }
        for n in &self.notes {
            out += &format!("(note: {n})\n");
        }
        clean(&out)
    }
}

/// The result of a search.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Issues {
    pub issues: Vec<Issue>,
    /// There are more issues than the limit allowed.
    pub more: bool,
    /// They say what the result cannot show.
    pub notes: Vec<String>,
    /// The fields that the text adds. Only the client fills it.
    pub show: Vec<String>,
}

impl Issues {
    pub fn to_json(&self) -> Json {
        record([("issues", Some(self.issues.iter().map(Issue::to_json).collect())), ("more", Some(self.more.into())), ("notes", some_list(&self.notes))])
    }

    /// The issues for a person, one line for each, and a line for each field that the search named.
    pub fn text(&self) -> String {
        let mut out = String::new();
        for i in &self.issues {
            out += &format!("{}  [{}]  {}\n", i.key, i.status, i.title);
            for f in &self.show {
                out += &format!("    {f}: {}\n", dash(&i.value(f).to_string()).replace('\n', "\n      "));
            }
        }
        if self.issues.is_empty() {
            out += "no issues\n";
        }
        if self.more {
            out += "(there are more issues; raise the limit)\n";
        }
        for n in &self.notes {
            out += &format!("(note: {n})\n");
        }
        clean(&out)
    }
}

/// The history of an issue, the oldest change first.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Changelog {
    pub key: String,
    pub entries: Vec<Entry>,
    /// The history is longer than the module reads. The newest changes are missing then.
    pub more: bool,
}

/// One changed field.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Entry {
    /// It is the same for the fields that changed together.
    pub id: String,
    pub created: String,
    pub author: String,
    pub author_id: String,
    pub field: String,
    /// The name of the field that the service gives. `field` can be another name for it.
    pub service_field: String,
    /// The id of the field in the service.
    pub field_id: String,
    pub from: String,
    pub to: String,
}

impl Changelog {
    pub fn to_json(&self) -> Json {
        let entry = |e: &Entry| {
            record([
                ("id", Some((&e.id).into())),
                ("created", Some((&e.created).into())),
                ("author", some(&e.author)),
                ("author_id", some(&e.author_id)),
                ("field", Some((&e.field).into())),
                ("service_field", some(&e.service_field)),
                ("field_id", some(&e.field_id)),
                ("from", Some((&e.from).into())),
                ("to", Some((&e.to).into())),
            ])
        };
        record([("key", Some((&self.key).into())), ("entries", Some(self.entries.iter().map(entry).collect())), ("more", Some(self.more.into()))])
    }

    /// The history for a person, one line for each changed field.
    pub fn text(&self) -> String {
        let line = |s: &str| dash(s).replace('\n', "\n    ");
        let mut out = String::new();
        for e in &self.entries {
            out += &format!("{}  {}  {}: {} -> {}\n", e.created, dash(&e.author), e.field, line(&e.from), line(&e.to));
        }
        if self.entries.is_empty() {
            out += "no changes\n";
        }
        if self.more {
            out += "(the history is longer; the newest changes are missing)\n";
        }
        clean(&out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_empty_field_in_json() {
        let fields = Fields::from([("a".into(), Value::default()), ("b".into(), Value::text("")), ("c".into(), Value::text("x"))]);
        let i = Issue { fields, nulls: vec!["b".into(), "c".into()], ..Issue::default() };
        assert_eq!(i.to_json().get("fields").plain(), r#"{"a":[],"b":null,"c":[{"text":"x"}]}"#);
    }
}
