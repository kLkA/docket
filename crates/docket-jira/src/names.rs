use crate::fields::{is_custom, is_standard};
use crate::{entries, get, Service};
use docket_base::json::{record, some, some_true, Value as Json};
use docket_base::text::{is_digit, is_letter, lower};
use docket_base::url::Values;
use docket_base::{line, Ctx, Result};
use docket_core::{Kind, Service as _};
use std::collections::HashMap;

/// A custom field of the site with a proposed name.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SiteField {
    /// The proposed name in the file with the fields. It is empty when `kind` is empty.
    pub name: String,
    pub id: String,
    /// One of the types of [`crate::Field`], or empty when this tool has none for the field.
    pub kind: String,
    pub many: bool,
    /// The name that Jira shows.
    pub title: String,
    /// The type that Jira gives.
    pub jira_type: String,
}

/// The result of [`Service::custom_fields`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SiteFields {
    pub fields: Vec<SiteField>,
}

impl SiteFields {
    pub fn to_json(&self) -> Json {
        let field = |f: &SiteField| {
            record([("name", some(&f.name)), ("id", Some((&f.id).into())), ("type", some(&f.kind)), ("many", some_true(f.many)), ("title", Some((&f.title).into())), ("jira_type", some(&f.jira_type))])
        };
        record([("fields", Some(self.fields.iter().map(field).collect()))])
    }

    /// A file for [`crate::parse_fields`], with the fields that this tool cannot use as comments.
    pub fn text(&self) -> String {
        let mut out = String::from("# Names for custom fields of the site. Keep the lines that you need, and change a name before the colon as you like.\n");
        for f in &self.fields {
            let title = line(&f.title);
            if f.kind.is_empty() {
                let kind = if f.jira_type.is_empty() { "it".into() } else { line(&f.jira_type) };
                out += &format!("# {title} ({}): this tool has no type for {kind}\n", f.id);
                continue;
            }
            let many = if f.many { ", many: true" } else { "" };
            out += &format!("{}: {{id: {}, type: {}{many}}} # {title}\n", f.name, f.id, f.kind);
        }
        if self.fields.is_empty() {
            out += "# Jira gave no such custom field.\n";
        }
        out
    }
}

/// Turns a type of the schema of Jira into a type of this tool.
pub fn kind_of(jira: &str) -> Option<Kind> {
    Some(match jira {
        "string" => Kind::Text,
        "number" => Kind::Number,
        "date" => Kind::Date,
        "option" => Kind::Option,
        "user" => Kind::Person,
        _ => return None,
    })
}

impl Service {
    /// Reads the custom fields of the site, by the order of the names. `matching` keeps the fields whose title has this text; empty keeps
    /// all.
    pub fn custom_fields(&self, ctx: &Ctx, matching: &str) -> Result<SiteFields> {
        // An anonymous call gives fewer fields and no error, so the account is checked first.
        self.account(ctx)?;
        let mut fields = self.call(ctx, &get("read the fields of the site", "/rest/api/3/field", Values::new()), |v| {
            let mut out = vec![];
            for r in entries(v)? {
                let schema = r.read_object("schema")?;
                let (id, title, jira_type, items) = (r.read_str("id")?, r.read_str("name")?, schema.read_str("type")?, schema.read_str("items")?);
                if !is_custom(&id) {
                    continue;
                }
                let many = jira_type == "array";
                let kind = kind_of(if many { &items } else { &jira_type });
                out.push(SiteField {
                    name: kind.map_or(String::new(), |_| proposed_name(&title)),
                    id,
                    kind: kind.map_or("", Kind::name).into(),
                    many: many && kind.is_some(),
                    title,
                    jira_type: if many { format!("a list of {items}") } else { jira_type },
                });
            }
            Ok(out)
        })?;
        // Two fields can have one title, and a title can be a name that this tool uses itself. The number of the field makes the name
        // different. The new name can meet another one, so the names are counted again until none has a second field.
        loop {
            let mut count: HashMap<String, usize> = HashMap::new();
            for f in &fields {
                *count.entry(f.name.clone()).or_default() += 1;
            }
            let mut again = false;
            for f in fields.iter_mut().filter(|f| !f.name.is_empty() && (count[&f.name] > 1 || taken(&f.name))) {
                f.name += &format!("_{}", f.id.trim_start_matches("customfield_"));
                again = true;
            }
            if !again {
                break;
            }
        }
        let matching = lower(matching);
        fields.retain(|f| lower(&f.title).contains(&matching));
        fields.sort_by(|a, b| (&a.name, &a.id).cmp(&(&b.name, &b.id)));
        Ok(SiteFields { fields })
    }
}

/// Keeps the letters and digits of a title. So a title cannot add anything to the file.
fn proposed_name(title: &str) -> String {
    let title = lower(title);
    let name = title.split(|c| !is_letter(c) && !is_digit(c)).filter(|p| !p.is_empty()).collect::<Vec<_>>().join("_");
    match name.chars().next() {
        None => "field".into(),
        Some(c) if !is_letter(c) => format!("field_{name}"),
        _ => name,
    }
}

/// Says that a name has another meaning here or in YAML.
fn taken(name: &str) -> bool {
    let own = ["field", "labels", "status", "type", "created", "updated", "reporter", "null", "true", "false", "yes", "no", "on", "off", "y", "n"];
    own.contains(&name) || is_standard(name)
}
