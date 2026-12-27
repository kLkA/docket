//! Changes of an issue.

use crate::errors::READ_AGAIN;
use crate::read::{Named, RawIssue, State};
use crate::{maybe, media, must, never, nodes, refusal, Operation, Service, PAGE_INFO, SERVICE};
use docket_base::http::{self, Body, Headers, Request};
use docket_base::json::{map, Value as Json};
use docket_base::text::{number, or, quote, same_letters};
use docket_base::url::{self, Url};
use docket_base::{Code, Ctx, Result};
use docket_core::{Attacher, Commenter, Creator, Editor, Field, Fields, IssueType, Kind, Linker, Move, Mover, Need, Relation, Value};

/// A field of docket with the way to read it.
pub(crate) struct Known {
    pub(crate) name: &'static str,
    kind: Kind,
    pub(crate) read: Option<fn(&RawIssue) -> Value>,
}

/// A project of Linear. In docket the word project is taken: it is the team.
pub(crate) const LINEAR_PROJECT: &str = "linear_project";

/// The fields that a write can set. Linear has no custom ones.
pub(crate) const FIELDS: [Known; 8] = [
    Known { name: "title", kind: Kind::Text, read: None },
    Known { name: "description", kind: Kind::Text, read: None },
    Known { name: "assignee", kind: Kind::Person, read: Some(|i| Value(i.assignee.iter().map(|u| u.item()).collect())) },
    Known { name: "priority", kind: Kind::Option, read: Some(|i| Value::text(priority_name(i.priority))) },
    Known { name: "estimate", kind: Kind::Number, read: Some(|i| Value::texts(i.estimate.map(number))) },
    Known { name: "due_date", kind: Kind::Date, read: Some(|i| Value::text(&i.due)) },
    Known { name: "parent", kind: Kind::Issue, read: Some(|i| Value::texts(i.parent.iter().map(|o| &o.key))) },
    Known { name: LINEAR_PROJECT, kind: Kind::Option, read: Some(|i| Value::texts(i.project.iter().map(|p| &p.name))) },
];

pub(crate) fn fields() -> Vec<Field> {
    FIELDS.iter().map(|f| Field { needed: f.name == "title", ..Field::new(f.name, f.kind) }).collect()
}

/// The names for the numbers of Linear. The number 0 is no priority, and that is an empty field.
const PRIORITIES: [&str; 5] = ["", "Urgent", "High", "Medium", "Low"];

pub(crate) fn priority_name(n: f64) -> String {
    match PRIORITIES.iter().enumerate().find(|(i, _)| *i as f64 == n) {
        Some((_, name)) => name.to_string(),
        None => number(n), // a number that the documentation does not have
    }
}

fn priority_number(name: &str) -> Option<usize> {
    PRIORITIES.iter().position(|p| same_letters(p, name))
}

const MAX_ESTIMATE: i64 = 64;

/// The text of a value, or "" when it is not there.
fn text_of(set: &Fields, name: &str) -> String {
    set.get(name).map(Value::to_string).unwrap_or_default()
}

pub(crate) fn check_values(set: &Fields) -> Result<()> {
    const TRIED: &str = "check the values";
    let v = text_of(set, "priority");
    if priority_number(&v).is_none() {
        let next = format!("use one of: {}; an empty value is no priority", PRIORITIES[1..].join(", "));
        return Err(refusal(Code::InvalidInput, TRIED, format!("Linear has no priority {}", quote(&v)), next).into());
    }
    let v = text_of(set, "estimate");
    if !v.is_empty() && !v.parse::<i64>().is_ok_and(|n| (0..=MAX_ESTIMATE).contains(&n)) {
        let next = "correct the value; Linear takes the nearest number of the scale of the team";
        return Err(refusal(Code::InvalidInput, TRIED, "an estimate must be a whole number from 0 to 64", next).into());
    }
    Ok(())
}

/// The first part of the key of an issue.
fn team_key(key: &str) -> &str {
    key.split('-').next().unwrap_or("")
}

impl Service {
    /// Turns values into the input of a mutation. An empty value is null, which clears a field, and for the description the empty text does.
    fn encode(&self, ctx: &Ctx, tried: &str, project: &str, set: &Fields) -> Result<Json> {
        let mut out = Json::Object(vec![]);
        for (name, v) in set {
            let text = v.to_string();
            let full = (!text.is_empty()).then_some(text.as_str());
            match name.as_str() {
                "title" => out.set("title", text.into()),
                "description" => out.set("description", text.into()),
                "assignee" => out.set("assigneeId", v.0.first().map(|i| i.id.clone()).into()),
                "priority" => out.set("priority", priority_number(&text).unwrap_or(0).into()),
                // check_values has looked at it
                "estimate" => out.set("estimate", full.map(|t| t.parse::<i64>().unwrap_or(0)).into()),
                "due_date" => out.set("dueDate", full.into()),
                "parent" => out.set("parentId", full.into()),
                LINEAR_PROJECT => out.set("projectId", full.map(|t| self.linear_project(ctx, tried, project, t)).transpose()?.into()),
                _ => {}
            }
        }
        Ok(out)
    }

    /// Finds a project of Linear by its name. It must belong to the team of the issue.
    fn linear_project(&self, ctx: &Ctx, tried: &str, project: &str, name: &str) -> Result<String> {
        let text = format!(
            "query TeamProjects($key: String!, $name: String!, $after: String) {{ teams(first: 2, after: $after, filter: {{ key: {{ eq: $key }} }}) {{ nodes {{ key projects(first: 50, filter: {{ name: {{ eqIgnoreCase: $name }} }}) {{ nodes {{ id name }} }} }}{PAGE_INFO} }} }}"
        );
        let o = Operation::new(tried, text).var("key", project).var("name", name);
        let (all, _) = self.pages(ctx, &o, "teams", |v| Ok((must(v, "key")?, nodes(v, "projects", Named::read)?)), &never)?;
        let mut fits = all.into_iter().filter(|(key, _)| key == project).flat_map(|(_, projects)| projects);
        let (cause, next) = match (fits.next(), fits.next()) {
            (Some(p), None) => return Ok(p.id),
            (None, _) => ("has no project", "give the whole name of a project of this team"),
            _ => ("has several projects", "set the project in the browser"),
        };
        Err(refusal(Code::InvalidInput, tried, format!("the team {project} {cause} {} in Linear", quote(name)), next).into())
    }

    /// Finds the ids of labels by their names. The own label of the team comes before the one of the workspace.
    fn labels(&self, ctx: &Ctx, tried: &str, project: &str, names: &[String]) -> Result<Vec<String>> {
        struct Label {
            label: Named,
            group: bool,
            /// The key of the team, or None for a label of the workspace.
            team: Option<String>,
        }
        let text = format!("query Labels($names: [String!], $after: String) {{ issueLabels(first: 100, after: $after, filter: {{ name: {{ in: $names }} }}) {{ nodes {{ id name isGroup team {{ key }} }}{PAGE_INFO} }} }}");
        let read = |v: &Json| Ok(Label { label: Named::read(v)?, group: v.read_bool("isGroup")?, team: maybe(v, "team", |t| must(t, "key"))? });
        let (all, _) = self.pages(ctx, &Operation::new(tried, text).var("names", names), "issueLabels", read, &never)?;
        let id = |name: &String| {
            let fits = || all.iter().filter(|l| l.label.name == *name && !l.group);
            // With several own labels the last one counts, and of the workspace the first one.
            let own = fits().rfind(|l| l.team.as_deref() == Some(project));
            own.or_else(|| fits().find(|l| l.team.is_none())).map(|l| l.label.id.clone()).ok_or_else(|| {
                let next = "use a label that is there, with the same letters, or make it in the browser";
                refusal(Code::InvalidInput, tried, format!("the team {project} has no label {}", quote(name)), next).into()
            })
        };
        names.iter().map(id).collect()
    }

    /// Sends the only request that changes an issue.
    fn update(&self, ctx: &Ctx, tried: &str, key: &str, input: Json) -> Result<()> {
        let o = Operation::new(tried, "mutation IssueUpdate($id: String!, $input: IssueUpdateInput!) { issueUpdate(id: $id, input: $input) { success } }");
        self.change(ctx, &o.var("id", key).var("input", input), "issueUpdate")
    }

    /// Sends a write that makes something, and gives a text of the new object, or None when the answer has no object.
    pub(crate) fn made(&self, ctx: &Ctx, o: &Operation, field: &str, object: &str, name: &str) -> Result<Option<String>> {
        self.call(ctx, o, &[field], |data| {
            let text = data.read_object(field)?.read_object(object)?.read_str(name)?;
            Ok((!text.is_empty()).then_some(text))
        })
    }

    /// Sends the file to the signed address. This is another server, so it does not get the token.
    fn put(&self, ctx: &Ctx, tried: &str, address: &str, headers: Headers, data: &[u8]) -> Result<()> {
        const NOTHING: &str = "; nothing was added to the issue";
        let Some(u) = Url::parse(address) else {
            // Without the address, because it holds the signature.
            return Err(refusal(Code::ServiceUnavailable, tried, format!("the address for the file is not valid{NOTHING}"), "try again later").into());
        };
        let api = http::Client::new(http::Config { service: SERVICE.into(), address: u.origin(), trace: self.cfg.trace.clone(), transport: self.cfg.transport.clone(), ..http::Config::default() })?;
        let query = url::decode(u.query.as_deref().unwrap_or(""));
        let r = Request { tried: tried.into(), method: "PUT", path: u.sent_path(), query, body: Body::Bytes(data.to_vec()), headers: headers.0, write: false };
        let status = api.call(ctx, &r)?.status;
        if status < 300 {
            return Ok(());
        }
        let again = "make a new plan and try again; the place for a file is valid for one minute";
        let (code, next) = match status {
            413 => (Code::TooLarge, "make the file smaller"),
            500.. => (Code::ServiceUnavailable, again),
            _ => (Code::ServiceRefused, again),
        };
        let mut x = refusal(code, tried, format!("the storage of Linear did not take the file ({status}){NOTHING}"), next);
        x.http_status = status;
        Err(x.into())
    }
}

impl Editor for Service {
    fn edit(&self, ctx: &Ctx, key: &str, set: &Fields, add: &[String], remove: &[String]) -> Result<()> {
        let tried = format!("change {key}");
        let mut input = self.encode(ctx, &tried, team_key(key), set)?;
        if !add.is_empty() {
            input.set("addedLabelIds", (&self.labels(ctx, &tried, team_key(key), add)?).into());
        }
        if !remove.is_empty() {
            // The ones of the issue, because another label can have the same name.
            let i = self.raw(ctx, &tried, key)?;
            input.set("removedLabelIds", i.labels.nodes.iter().filter(|l| remove.contains(&l.name)).map(|l| &l.id).collect());
        }
        self.update(ctx, &tried, key, input)
    }
}

impl Mover for Service {
    /// Linear names no limits for a move, so these are all other statuses of the team.
    fn moves(&self, ctx: &Ctx, key: &str) -> Result<Vec<Move>> {
        let text = "query Moves($id: String!) { issue(id: $id) { state { id type } team { requirePriorityToLeaveTriage states(first: 250) { nodes { id name type position } } } } }";
        let o = Operation::new(format!("read the moves of {key}"), text).var("id", key).about(key);
        let (now, triage, first, states) = self.call(ctx, &o, &["issue"], |data| {
            let i = data.read_object("issue")?;
            let (state, team) = (i.read_object("state")?, i.read_object("team")?);
            Ok((must(state, "id")?, must(state, "type")? == "triage", team.read_bool("requirePriorityToLeaveTriage")?, State::all(team)?))
        })?;
        let priority = triage && first; // the team wants one before an issue leaves the triage
        let of = |x: State| Move {
            done: x.done(),
            id: x.id,
            name: x.name.clone(),
            to: x.name,
            takes: if priority { vec!["priority".into()] } else { vec![] },
            needs: if priority { vec![Need { name: "priority".into(), label: "Priority".into() }] } else { vec![] },
        };
        Ok(states.into_iter().filter(|x| x.id != now).map(of).collect())
    }

    fn make(&self, ctx: &Ctx, key: &str, to: &Move, set: &Fields) -> Result<()> {
        let tried = format!("move {key} to {}", to.to);
        let mut input = self.encode(ctx, &tried, team_key(key), set)?;
        input.set("stateId", (&to.id).into());
        self.update(ctx, &tried, key, input)
    }
}

impl Commenter for Service {
    fn add(&self, ctx: &Ctx, key: &str, text: &str) -> Result<String> {
        let tried = format!("write a comment on {key}");
        let o = Operation::new(tried.as_str(), "mutation CommentCreate($input: CommentCreateInput!) { commentCreate(input: $input) { success comment { id } } }");
        self.made(ctx, &o.var("input", map([("issueId", key.into()), ("body", text.into())])), "commentCreate", "comment", "id")?
            .ok_or_else(|| refusal(Code::OutcomeUnknown, &tried, "Linear took the comment and gave no id for it", READ_AGAIN).into())
    }

    fn edit(&self, ctx: &Ctx, key: &str, id: &str, text: &str) -> Result<()> {
        let o = Operation::new(format!("change the comment {id} of {key}"), "mutation CommentUpdate($id: String!, $input: CommentUpdateInput!) { commentUpdate(id: $id, input: $input) { success } }");
        self.change(ctx, &o.var("id", id).var("input", map([("body", text.into())])), "commentUpdate")
    }
}

impl Creator for Service {
    /// Linear has no types of issues.
    fn types(&self, _: &Ctx, _: &str) -> Result<Vec<IssueType>> {
        Ok(vec![])
    }

    fn needs(&self, _: &Ctx, _: &str, _: &IssueType) -> Result<Vec<Need>> {
        Ok(vec![Need { name: "title".into(), label: "title".into() }])
    }

    fn create(&self, ctx: &Ctx, project: &str, _: &IssueType, set: &Fields, labels: &[String]) -> Result<String> {
        let tried = format!("create an issue in {project}");
        let t = self.team(ctx, &tried, project)?;
        let mut input = self.encode(ctx, &tried, project, set)?;
        input.set("teamId", t.team.id.into());
        if !labels.is_empty() {
            input.set("labelIds", (&self.labels(ctx, &tried, project, labels)?).into());
        }
        let o = Operation::new(tried, "mutation IssueCreate($input: IssueCreateInput!) { issueCreate(input: $input) { success issue { identifier } } }");
        // Without a key the core says that there is none.
        Ok(self.made(ctx, &o.var("input", input), "issueCreate", "issue", "identifier")?.unwrap_or_default())
    }
}

// The texts of links. Linear stores one direction: the first issue blocks the second one, or is a duplicate of it.
pub(crate) const BLOCKS: &str = "blocks";
pub(crate) const BLOCKED: &str = "is blocked by";
pub(crate) const RELATED: &str = "is related to";
pub(crate) const DUPLICATE: &str = "is a duplicate of";
pub(crate) const DUPLICATED: &str = "is duplicated by";

pub(crate) fn out_text(kind: &str) -> String {
    match kind {
        "blocks" => BLOCKS,
        "duplicate" => DUPLICATE,
        "related" => RELATED,
        _ => kind,
    }
    .into()
}

pub(crate) fn in_text(kind: &str) -> String {
    match kind {
        "blocks" => BLOCKED,
        "duplicate" => DUPLICATED,
        "related" => RELATED,
        _ => kind,
    }
    .into()
}

impl Linker for Service {
    /// A duplicate is not among them: it also closes the issue, and a plan could not show that.
    fn relations(&self, _: &Ctx) -> Result<Vec<Relation>> {
        Ok([BLOCKS, BLOCKED, RELATED].map(|t| Relation { id: t.into(), text: t.into() }).into())
    }

    /// Linear replaces another link between the two issues, and the plan does not show that, so docket refuses then.
    fn link(&self, ctx: &Ctx, key: &str, relation: &Relation, other: &str) -> Result<()> {
        let tried = format!("link {key} {} {other}", relation.text);
        let i = docket_core::Service::issue(self, ctx, key)?;
        if let Some(l) = i.links.iter().find(|l| l.key == other) {
            let cause = format!("{key} has the link {} to {other}, and Linear could replace it", quote(&l.relation));
            return Err(refusal(Code::Conflict, &tried, cause, "remove the old link in the browser first").into());
        }
        let (from, to, kind) = match relation.id.as_str() {
            BLOCKED => (other, key, "blocks"),
            RELATED => (key, other, "related"),
            _ => (key, other, "blocks"),
        };
        let o = Operation::new(tried, "mutation IssueRelationCreate($input: IssueRelationCreateInput!) { issueRelationCreate(input: $input) { success } }");
        self.change(ctx, &o.var("input", map([("issueId", from.into()), ("relatedIssueId", to.into()), ("type", kind.into())])), "issueRelationCreate")
    }
}

impl Attacher for Service {
    /// The documentation names no size.
    fn limit(&self, _: &Ctx) -> Result<u64> {
        Ok(0)
    }

    /// Linear needs three requests: a place for the file, the file itself, and the attachment. The issue changes only with the last one.
    fn attach(&self, ctx: &Ctx, key: &str, name: &str, data: &[u8]) -> Result<String> {
        struct Place {
            upload: String,
            asset: String,
            headers: Headers,
        }
        let tried = format!("add the file {name} to {key}");
        let kind = media::of(name);
        let text = "mutation FileUpload($type: String!, $name: String!, $size: Int!) { fileUpload(contentType: $type, filename: $name, size: $size) { success uploadFile { uploadUrl assetUrl contentType headers { key value } } } }";
        let o = Operation::new(tried.as_str(), text).var("type", &kind).var("name", name).var("size", data.len());
        let place = self.call(ctx, &o, &["fileUpload"], |v| {
            maybe(v.read_object("fileUpload")?, "uploadFile", |f| {
                let mut headers = Headers::default();
                headers.set("Content-Type", f.read_str("contentType")?);
                headers.set("Cache-Control", "public, max-age=31536000");
                for h in f.read_list("headers")? {
                    headers.set(&h.read_str("key")?, h.read_str("value")?);
                }
                Ok(Place { upload: f.read_str("uploadUrl")?, asset: f.read_str("assetUrl")?, headers })
            })
        })?;
        let Some(mut p) = place.filter(|p| !p.upload.is_empty() && !p.asset.is_empty()) else {
            return Err(refusal(Code::ServiceRefused, &tried, "Linear gave no place for the file, and nothing was added to the issue", "try again later").into());
        };
        let sent = or(p.headers.get("Content-Type"), &kind).to_string();
        p.headers.set("Content-Type", sent);
        self.put(ctx, &tried, &p.upload, p.headers, data)?;
        let o = Operation::new(tried.as_str(), "mutation AttachmentCreate($input: AttachmentCreateInput!) { attachmentCreate(input: $input) { success attachment { id } } }");
        let input = map([("issueId", key.into()), ("title", name.into()), ("url", p.asset.into())]);
        self.made(ctx, &o.var("input", input), "attachmentCreate", "attachment", "id")?
            .ok_or_else(|| refusal(Code::OutcomeUnknown, &tried, "Linear took the attachment and gave no id for it", "look at the issue in the browser; send it again only if it is not there").into())
    }
}
