//! The changes of an issue.

use crate::write::{priority_name, BLOCKED, BLOCKS, DUPLICATE, DUPLICATED, LINEAR_PROJECT, RELATED};
use crate::{maybe, maybe_number, must, never, List, Part, Read, Service, User};
use docket_base::json::Value as Json;
use docket_base::text::number;
use docket_base::{Ctx, Result};
use docket_core::{Changelog, Entry, Historian};

const CHANGE_FIELDS: &str = "id createdAt actor { id name displayName email } botActor { name } fromTitle toTitle fromState { name } toState { name } fromAssignee { id name displayName email } toAssignee { id name displayName email } fromPriority toPriority fromEstimate toEstimate fromDueDate toDueDate fromParent { identifier } toParent { identifier } fromProject { name } toProject { name } fromTeam { key } toTeam { key } addedLabels { name } removedLabels { name } archived trashed updatedDescription relationChanges { type identifier }";

/// One entry of the history: the head of it, and the changed values with the names of the fields in docket and in Linear.
struct Change {
    head: Entry,
    values: Vec<(&'static str, &'static str, String, String)>,
}

/// The second letters of the codes of a changed link. The first one is a for added and r for removed. The codes for a link whose other issue was
/// closed or opened again are no change of this issue.
fn relation(code: u8) -> Option<&'static str> {
    Some(match code {
        b'x' => BLOCKS,
        b'b' => BLOCKED,
        b'r' => RELATED,
        b'd' => DUPLICATE,
        b'm' => DUPLICATED,
        _ => return None,
    })
}

fn read(c: &Json) -> Read<Change> {
    let mut head = Entry { id: must(c, "id")?, created: c.read_str("createdAt")?, ..Entry::default() };
    let bot = maybe(c, "botActor", |v| v.read_str("name"))?;
    if let Some(u) = maybe(c, "actor", User::read)? {
        (head.author, head.author_id) = (u.name().into(), u.id);
    } else if let Some(name) = bot {
        head.author = name;
    }
    let mut values = Vec::new();
    let mut pair = |field, own, from: String, to: String| {
        if from != to {
            values.push((field, own, from, to));
        }
    };
    let text = |key: &str| c.read_str(key);
    let name = |key: &str| Ok(maybe(c, key, |v| must(v, "name"))?.unwrap_or_default());
    let person = |key: &str| Ok(maybe(c, key, User::read)?.map_or(String::new(), |u| u.name().into()));
    let count = |key: &str, show: fn(f64) -> String| Ok(maybe_number(c, key)?.map_or(String::new(), show));
    let issue = |key: &str| Ok(maybe(c, key, |v| must(v, "identifier"))?.unwrap_or_default());
    let team = |key: &str| Ok(maybe(c, key, |v| must(v, "key"))?.unwrap_or_default());
    pair("title", "title", text("fromTitle")?, text("toTitle")?);
    pair("status", "state", name("fromState")?, name("toState")?);
    pair("assignee", "assignee", person("fromAssignee")?, person("toAssignee")?);
    pair("priority", "priority", count("fromPriority", priority_name)?, count("toPriority", priority_name)?);
    pair("estimate", "estimate", count("fromEstimate", number)?, count("toEstimate", number)?);
    pair("due_date", "dueDate", text("fromDueDate")?, text("toDueDate")?);
    pair("parent", "parent", issue("fromParent")?, issue("toParent")?);
    pair(LINEAR_PROJECT, "project", name("fromProject")?, name("toProject")?);
    pair("team", "team", team("fromTeam")?, team("toTeam")?);
    for l in c.read_list("removedLabels")? {
        pair("labels", "labels", l.read_str("name")?, String::new());
    }
    for l in c.read_list("addedLabels")? {
        pair("labels", "labels", String::new(), l.read_str("name")?);
    }
    // Linear gives neither the old nor the new text.
    if c.read_bool("updatedDescription")? {
        pair("description", "description", String::new(), "(changed; Linear does not give the text)".into());
    }
    for field in ["archived", "trashed"] {
        let now = c.read_bool(field)?;
        if !c.get(field).is_null() {
            pair(field, field, (!now).to_string(), now.to_string());
        }
    }
    for r in c.read_list("relationChanges")? {
        let (code, key) = (r.read_str("type")?, r.read_str("identifier")?);
        let &[how, what] = code.as_bytes() else { continue };
        let Some(what) = relation(what) else { continue };
        let link = format!("{what} {key}");
        match how {
            b'a' => pair("links", "relations", String::new(), link),
            b'r' => pair("links", "relations", link, String::new()),
            _ => {}
        }
    }
    Ok(Change { head, values })
}

impl Historian for Service {
    /// Linear gives the newest changes first, so docket reads all of them.
    fn history(&self, ctx: &Ctx, key: &str) -> Result<Changelog> {
        let p = Part { field: "history", nodes: CHANGE_FIELDS, item: read };
        let (all, _) = self.part(ctx, &format!("read the changelog of {key}"), key, &p, List::start(), &never)?;
        let mut out = Changelog { key: key.into(), ..Changelog::default() };
        for c in all.into_iter().rev() {
            for (field, own, from, to) in c.values {
                out.entries.push(Entry { field: field.into(), service_field: own.into(), from, to, ..c.head.clone() });
            }
        }
        Ok(out)
    }
}
