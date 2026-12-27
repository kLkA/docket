use crate::{is_number, refused};
use docket_base::json::{self, record, Value as Json};
use docket_base::yaml::{self, Problems};
use docket_base::{files, hash, text, Code, Error, Result};
use docket_core::{Item, Kind, Value};
use std::collections::BTreeMap;

/// Names for the custom fields of a site.
pub type Fields = BTreeMap<String, Field>;

/// A custom field.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Field {
    /// The id in Jira, such as `customfield_10010`. A standard field has no such id and cannot get a second name.
    pub id: String,
    /// It is text, number, date, option or person.
    pub kind: String,
    /// The field holds a list.
    pub many: bool,
}

/// A field of docket with its form in the REST API.
#[derive(Clone)]
pub struct Known {
    pub field: docket_core::Field,
    pub id: String,
    /// The part of a JSON object that holds the value, or "" when the value is no object.
    part: &'static str,
}

const TYPES: [Kind; 5] = [Kind::Text, Kind::Number, Kind::Date, Kind::Option, Kind::Person];

fn standard() -> [Known; 11] {
    let known = |field: docket_core::Field, id: &str, part| Known { field, id: id.into(), part };
    let new = docket_core::Field::new;
    [
        known(new("title", Kind::Text).needed(), "summary", ""),
        known(new("description", Kind::Text), "description", ""),
        known(new("priority", Kind::Option).needed(), "priority", "name"),
        known(new("assignee", Kind::Person), "assignee", "accountId"),
        known(new("due_date", Kind::Date), "duedate", ""),
        known(new("parent", Kind::Issue), "parent", "key"),
        known(new("components", Kind::Option).many(), "components", "name"),
        known(new("fix_versions", Kind::Option).many(), "fixVersions", "name"),
        known(new("affects_versions", Kind::Option).many(), "versions", "name"),
        known(new("environment", Kind::Text), "environment", ""),
        known(new("resolution", Kind::Option), "resolution", "name"),
    ]
}

/// Says if a standard field has this name.
pub fn is_standard(name: &str) -> bool {
    standard().iter().any(|s| s.field.name == name)
}

/// Reads a file with the names of fields.
pub fn load_fields(file: &str) -> Result<Fields> {
    let tried = format!("read the file {file}");
    let raw = files::read(file).map_err(|_| refused(Code::InvalidInput, &tried, "the file cannot be read", "check the path"))?;
    parse_fields(&raw).map_err(|e| e.map(|r| r.tried = tried))
}

fn bad(cause: impl Into<String>) -> Error {
    refused(Code::InvalidInput, "read the names of the fields", cause, "correct the file with the fields").into()
}

/// Reads the names of fields in YAML, one line for each:
///
/// ```yaml
/// reviewer: {id: customfield_10010, type: person}
/// areas: {id: customfield_10011, type: option, many: true}
/// ```
pub fn parse_fields(raw: &[u8]) -> Result<Fields> {
    const NAME: &str = "jira.Field";
    let documents = yaml::documents(raw).map_err(bad)?;
    let mut out = Fields::new();
    let mut p = Problems::default();
    for (name, n) in documents.first().map_or(vec![], |d| d.map("jira.Fields", &mut p)) {
        let mut f = Field::default();
        for (k, v) in n.map(NAME, &mut p) {
            match k {
                "id" => f.id = v.text(&mut p),
                "type" => f.kind = v.text(&mut p),
                "many" => f.many = v.bool(&mut p),
                _ => n.unknown(k, NAME, &mut p),
            }
        }
        out.insert(name.into(), f);
    }
    p.end().map_err(bad)?;
    if documents.len() > 1 {
        return Err(bad("the file holds more than one document"));
    }
    check(&out)?;
    Ok(out)
}

pub fn is_custom(id: &str) -> bool {
    id.strip_prefix("customfield_").is_some_and(is_number)
}

pub fn check(fields: &Fields) -> Result<()> {
    let mut ids: BTreeMap<&str, &str> = BTreeMap::new();
    for (n, f) in fields {
        if n == "labels" || n == "status" || is_standard(n) {
            return Err(bad(format!("the field {n} has the name of a standard field")));
        }
        if !is_custom(&f.id) {
            return Err(bad(format!("the field {n} needs the id of a custom field, such as customfield_10010")));
        }
        if let Some(other) = ids.insert(&f.id, n) {
            return Err(bad(format!("the fields {other} and {n} have the same id")));
        }
        if !TYPES.iter().any(|t| t.name() == f.kind) {
            return Err(bad(format!("the type of the field {n} must be text, number, date, option or person")));
        }
    }
    Ok(())
}

/// A short hash, or "" without fields.
pub fn version(fields: &Fields) -> String {
    if fields.is_empty() {
        return String::new();
    }
    let field = |f: &Field| record([("ID", Some((&f.id).into())), ("Type", Some((&f.kind).into())), ("Many", Some(f.many.into()))]);
    let all = Json::Object(fields.iter().map(|(n, f)| (n.clone(), field(f))).collect());
    hash::brief(all.encode().as_bytes())
}

/// The standard fields and the custom ones by name.
pub fn all(custom: &Fields) -> BTreeMap<String, Known> {
    let mut out: BTreeMap<_, _> = standard().into_iter().map(|s| (s.field.name.clone(), s)).collect();
    for (n, f) in custom {
        let kind = Kind::named(&f.kind).unwrap_or(Kind::Text);
        let part = match kind {
            Kind::Option => "value",
            Kind::Person => "accountId",
            _ => "",
        };
        out.insert(n.clone(), Known { field: docket_core::Field { name: n.clone(), kind, many: f.many, needed: false }, id: f.id.clone(), part });
    }
    out
}

impl Known {
    /// Turns the JSON of a field into a value. A value of another form than the type says is not empty, so it gets a text of its own. The
    /// hash in it makes a change visible.
    pub fn read(&self, v: &Json) -> Value {
        let is_list = matches!(v, Json::Array(_));
        if v.is_null() || *v == Json::from("") || is_list && v.list().is_empty() {
            return Value::default();
        }
        if is_list != self.field.many {
            return self.unreadable(v);
        }
        let mut out = Value::default();
        for x in if is_list { v.list() } else { std::slice::from_ref(v) } {
            let mut item = Item { id: String::new(), text: if self.part.is_empty() { x.text() } else { x.get(self.part).text() }.into() };
            match (self.field.kind, x.number()) {
                (Kind::Number, Some(n)) => item.text = text::number(n),
                (Kind::Person, _) => item = Item { id: item.text, text: x.get("displayName").text().into() },
                _ => {}
            }
            if item.id.is_empty() && item.text.is_empty() || self.field.kind == Kind::Number && !x.text().is_empty() {
                return self.unreadable(v);
            }
            out.0.push(item);
        }
        out
    }

    fn unreadable(&self, v: &Json) -> Value {
        let list = if self.field.many { "a list of the type " } else { "" };
        Value::text(format!("(a value that cannot be read as {list}{}, {})", self.field.kind.name(), hash::brief(v.canonical().encode().as_bytes())))
    }

    /// Turns a value into the JSON of a field. Nothing clears it.
    pub fn encode(&self, v: &Value) -> Json {
        let one = |i: &Item| match self.field.kind {
            Kind::Person => json::map([(self.part, (&i.id).into())]),
            Kind::Number => Json::Number(i.text.clone()),
            _ if !self.part.is_empty() => json::map([(self.part, (&i.text).into())]),
            _ => (&i.text).into(),
        };
        if self.field.many {
            return v.0.iter().map(one).collect();
        }
        v.0.first().map_or(Json::Null, one)
    }
}
