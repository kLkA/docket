//! A fake of the parts of the Jira Cloud REST API that this module calls. It holds an invented project, keeps changes in memory, and needs no
//! network.
//!
//! The token chooses the account: [`token`] turns the name of an account into its token.

use crate::{parse_fields, reads, Config};
use docket_base::http::{Fake, Handler, Response, Wire};
use docket_base::json::{map, Value as Json};
use docket_base::static_token;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::{Arc, Mutex, MutexGuard};

/// The accounts of the fake, the one with every right first.
///
///   - reader may only read
///   - guest sees no issue
///   - expired gets 401
///   - silent has a failed login that the service answers with 200 and an empty result
///   - scoped has a token without the scope for writes
///   - busy gets 429, down gets 503
pub const ACCOUNTS: &[&str] = &["full", "reader", "guest", "expired", "silent", "scoped", "busy", "down"];

/// The address of the fake.
pub const SITE: &str = "https://demo.example";
/// The e-mail of every account.
pub const EMAIL: &str = "ana@demo.example";

/// An example of a rules file for the project DEMO.
pub const RULES: &str = include_str!("rules.yaml");
/// An example of a file with the names of custom fields.
pub const FIELDS: &str = include_str!("fields.yaml");

const TOKEN: &str = "demo-token-";

/// The token of an account.
pub fn token(account: &str) -> String {
    format!("{TOKEN}{account}")
}

/// The fake. Every clone is the same service.
#[derive(Clone)]
pub struct Server(Arc<Mutex<State>>);

struct State {
    issues: BTreeMap<String, Issue>,
    links: Vec<LinkOf>,
    writes: usize,
    reverse: bool,
    drop: bool,
    /// The status of every write, when it is not zero.
    fail_write: u16,
    upload_limit: i64,
    /// The projects that a client made.
    made: HashMap<String, Json>,
    /// The custom fields.
    fields: Vec<Json>,
    /// The custom fields of DEMO.
    in_project: HashSet<String>,
    /// The new targets of transitions.
    redirect: HashMap<String, String>,
    /// The new keys of issues.
    moved: HashMap<String, String>,
}

#[derive(Default)]
struct Issue {
    summary: String,
    description: String,
    status: String,
    kind: String,
    priority: String,
    assignee: String,
    due: String,
    parent: String,
    labels: Vec<String>,
    custom: BTreeMap<String, Json>,
    comments: Vec<Json>,
    updated: usize,
    history: Vec<Json>,
    files: BTreeMap<String, String>,
}

struct LinkOf {
    kind: String,
    /// It shows the outward text.
    from: String,
    to: String,
}

/// The id, the outward and the inward text of each type.
const LINK_TYPES: [[&str; 3]; 3] = [["1000", "blocks", "is blocked by"], ["1001", "relates to", "relates to"], ["1002", "duplicates", "is duplicated by"]];

/// The largest number of entries that the fake gives in one answer for lists of metadata and changes. A client must read on also when it asked
/// for more.
const PAGE: usize = 2;

const ISSUE_TYPES: [(&str, &str); 3] = [("1", "Task"), ("2", "Bug"), ("3", "Sub-task")];

const PEOPLE: [(&str, &str); 3] = [("acc-ana", "Ana Demo"), ("acc-ben", "Ben Demo"), ("acc-benita", "Benita Sample")];

/// The moves from each status: id, name and target. The statuses are sorted.
const WORKFLOW: [(&str, &[[&str; 3]]); 4] = [
    ("Done", &[]),
    ("In Progress", &[["31", "Send to review", "Review"], ["41", "Stop", "To Do"]]),
    ("Review", &[["51", "Accept", "Done"], ["61", "Reject", "In Progress"]]),
    ("To Do", &[["11", "Start", "In Progress"], ["21", "Close", "Done"]]),
];

/// The fields with a large text. Version 2 gives them as text, version 3 as a document.
const RICH_TEXT: [&str; 2] = ["description", "customfield_10012"];

/// The fields of the transition 51: id, name and if it is needed.
const MOVE_FIELDS: [(&str, &str, bool); 2] = [("fixVersions", "Fix versions", false), ("resolution", "Resolution", true)];

fn move_fields(id: &str) -> &'static [(&'static str, &'static str, bool)] {
    if id == "51" {
        &MOVE_FIELDS
    } else {
        &[]
    }
}

/// The fields of a new issue. Only a Bug needs a priority.
fn create_fields(kind: &str) -> Vec<Json> {
    let field =
        |id: &str, name: &str, required: bool, def: bool| map([("fieldId", id.into()), ("key", id.into()), ("name", name.into()), ("required", required.into()), ("hasDefaultValue", def.into())]);
    vec![
        field("summary", "Summary", true, false),
        field("project", "Project", true, false),
        field("issuetype", "Issue Type", true, false),
        field("reporter", "Reporter", true, false),
        field("customfield_10011", "Team", true, true),
        field("priority", "Priority", kind == "2", false),
    ]
}

fn name_of(id: &str) -> &'static str {
    PEOPLE.iter().find(|(i, _)| *i == id).map_or("", |(_, n)| n)
}

fn person(id: &str) -> Json {
    if id.is_empty() {
        return Json::Null;
    }
    map([("accountId", id.into()), ("displayName", name_of(id).into())])
}

fn list(all: impl IntoIterator<Item = Json>) -> Json {
    all.into_iter().collect()
}

fn named(name: &str) -> Json {
    map([("name", name.into())])
}

fn history(id: impl Into<Json>, who: &str, at: &str, field_id: &str, field: &str, change: [&str; 2]) -> Json {
    let item = map([("field", field.into()), ("fieldId", field_id.into()), ("fromString", change[0].into()), ("toString", change[1].into())]);
    map([("id", id.into()), ("author", person(who)), ("created", at.into()), ("items", list([item]))])
}

fn comment(id: impl Into<Json>, who: &str, at: &str, body: &str) -> Json {
    map([("id", id.into()), ("author", person(who)), ("created", at.into()), ("body", body.into())])
}

/// A text in the form of version 3 of the API.
fn document(text: &str) -> Json {
    let line = |l: &str| map([("type", "paragraph".into()), ("content", list([map([("type", "text".into()), ("text", l.into())])]))]);
    map([("type", "doc".into()), ("version", 1.into()), ("content", text.split('\n').map(line).collect())])
}

fn schema(kind: &str, items: &str) -> Json {
    if items.is_empty() {
        map([("type", kind.into())])
    } else {
        map([("type", kind.into()), ("items", items.into())])
    }
}

/// What Jira makes of a type.
fn schema_of(kind: &str) -> Json {
    match kind {
        "textarea" => schema("string", ""),
        "float" => schema("number", ""),
        "datepicker" => schema("date", ""),
        "select" => schema("option", ""),
        "multiselect" => schema("array", "option"),
        "userpicker" => schema("user", ""),
        "multiuserpicker" => schema("array", "user"),
        _ => Json::Null,
    }
}

const CUSTOM: [(&str, &str, &str, &str); 4] = [
    ("customfield_10010", "Reviewer", "user", ""),
    ("customfield_10012", "Steps to repeat", "string", ""),
    ("customfield_10013", "Testers", "array", "user"),
    ("customfield_10014", "Started at", "datetime", ""),
];

impl Default for Server {
    fn default() -> Server {
        Server::new()
    }
}

impl Server {
    /// A fake with the invented project DEMO.
    pub fn new() -> Server {
        let mut second = comment("101", "acc-ana", "2030-01-02T09:30:00.000+0000", "The fix is on the way.");
        second.set("visibility", map([("type", "role".into()), ("value", "Developers".into()), ("identifier", "Developers".into())]));
        let one = Issue {
            summary: "The export has no header row".into(),
            description: "The first line of the file must hold the names of the columns.".into(),
            status: "In Progress".into(),
            kind: "Bug".into(),
            priority: "High".into(),
            assignee: "acc-ana".into(),
            labels: vec!["area-export".into()],
            custom: [("customfield_10010".into(), Json::Null), ("customfield_10012".into(), "Export a list.\nOpen the file.".into())].into(),
            comments: vec![comment("100", "acc-ben", "2030-01-02T09:00:00.000+0000", "I can reproduce it."), second],
            history: vec![
                history("9001", "acc-ben", "2030-01-01T09:00:00.000+0000", "priority", "priority", ["Low", "High"]),
                history("9002", "acc-ana", "2030-01-01T10:00:00.000+0000", "assignee", "assignee", ["", "Ana Demo"]),
                history("9003", "acc-ana", "2030-01-02T08:00:00.000+0000", "status", "status", ["To Do", "In Progress"]),
            ],
            ..Issue::default()
        };
        let two = Issue { summary: "Add a dark theme".into(), status: "To Do".into(), kind: "Task".into(), priority: "Low".into(), ..Issue::default() };
        let field = |(id, name, kind, items): (&str, &str, &str, &str)| {
            let locked = id == "customfield_10014";
            map([("id", id.into()), ("name", name.into()), ("schema", schema(kind, items)), ("screensCount", 3.into()), ("contextsCount", 1.into()), ("isLocked", locked.into())])
        };
        Server(Arc::new(Mutex::new(State {
            issues: [("DEMO-1".into(), one), ("DEMO-2".into(), two)].into(),
            links: vec![],
            writes: 0,
            reverse: false,
            drop: false,
            fail_write: 0,
            upload_limit: 1 << 30,
            made: HashMap::new(),
            fields: CUSTOM.map(field).to_vec(),
            in_project: HashSet::from(["customfield_10010".into()]),
            redirect: HashMap::new(),
            moved: HashMap::new(),
        })))
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The settings of a service that talks to this fake with an account.
    pub fn config(&self, account: &str) -> Config {
        Config {
            site: SITE.into(),
            email: EMAIL.into(),
            token: Some(static_token(&token(account))),
            transport: Some(Arc::new(Fake(Arc::new(self.clone())))),
            fields: parse_fields(FIELDS.as_bytes()).expect("the file is a part of this crate"),
            ..Config::default()
        }
    }

    /// The number of changes.
    pub fn writes(&self) -> usize {
        self.state().writes
    }

    /// Makes the fake store a new link in the other direction.
    pub fn reverse_links(&self) {
        self.state().reverse = true;
    }

    /// Makes the fake take every write and do nothing.
    pub fn drop_writes(&self) {
        self.state().drop = true;
    }

    /// Makes the fake answer every write with this status.
    pub fn fail_writes(&self, status: u16) {
        self.state().fail_write = status;
    }

    /// Sets the size of the largest attachment in bytes. A negative value switches attachments off.
    pub fn limit_uploads(&self, bytes: i64) {
        self.state().upload_limit = bytes;
    }

    /// Gives a transition another target, as an admin would do. An empty target removes it.
    pub fn change_transition(&self, id: &str, to: &str) {
        self.state().redirect.insert(id.into(), to.into());
    }

    /// Moves an issue to another project. The old key still finds it, as in Jira.
    pub fn move_issue(&self, key: &str, to: &str) {
        let mut s = self.state();
        if let Some(i) = s.issues.remove(key) {
            s.issues.insert(to.into(), i);
            s.moved.insert(key.into(), to.into());
        }
    }

    /// The content of the new attachments of an issue by name.
    pub fn attachments(&self, key: &str) -> BTreeMap<String, String> {
        self.state().issues[key].files.clone()
    }

    fn with(&self, key: &str, f: impl FnOnce(&mut Issue)) {
        f(self.state().issues.entry(key.into()).or_default());
    }

    /// Adds a comment, as another person would do.
    pub fn add_comment(&self, key: &str, text: &str) {
        self.with(key, |i| {
            i.comments.push(comment((500 + i.updated).to_string(), "acc-ben", "2030-01-02T11:00:00.000+0000", text));
            i.updated += 1;
        });
    }

    /// Adds a change of a field to the changelog and changes nothing else.
    pub fn add_history(&self, key: &str, field: &str, from: &str, to: &str) {
        self.with(key, |i| i.history.push(history((8000 + i.history.len()).to_string(), "acc-ben", "2030-01-02T13:00:00.000+0000", field, field, [from, to])));
    }

    /// Changes an issue, as another person would do. The field is status, summary, priority, assignee, label (adds one), comment (a new text
    /// for the last comment), or the id of a custom field with a person. It uses the names of Jira.
    pub fn change(&self, key: &str, field: &str, value: &str) {
        self.with(key, |i| {
            i.updated += 1;
            match field {
                "status" => i.status = value.into(),
                "summary" => i.summary = value.into(),
                "priority" => i.priority = value.into(),
                "assignee" => i.assignee = value.into(),
                "label" => i.labels.push(value.into()),
                "comment" => {
                    if let Some(c) = i.comments.last_mut() {
                        c.set("body", value.into());
                    }
                }
                _ => {
                    i.custom.insert(field.into(), person(value));
                }
            }
        });
    }
}

impl Issue {
    fn view(&self, key: &str) -> Json {
        let or_null = |s: &str, v: Json| if s.is_empty() { Json::Null } else { v };
        let mut f = map([
            ("summary", (&self.summary).into()),
            ("description", (&self.description).into()),
            ("status", named(&self.status)),
            ("issuetype", named(&self.kind)),
            ("priority", named(&self.priority)),
            ("assignee", person(&self.assignee)),
            ("labels", self.labels.iter().map(Json::from).collect()),
            ("duedate", or_null(&self.due, (&self.due).into())),
            ("reporter", person("acc-ben")),
            ("created", "2030-01-01T08:00:00.000+0000".into()),
            ("updated", format!("2030-01-02T10:{:02}:00.000+0000", self.updated).into()),
        ]);
        if !self.parent.is_empty() {
            f.set("parent", map([("key", (&self.parent).into())]));
        }
        for (k, v) in &self.custom {
            f.set(k, v.clone());
        }
        map([("key", key.into()), ("fields", f)])
    }

    fn set(&mut self, fields: &Json) {
        let whole = |v: &Json| match v.get("accountId").text() {
            "" => v.clone(),
            id => person(id),
        };
        for (k, v) in fields.members() {
            match k.as_str() {
                "summary" => self.summary = v.text().into(),
                "description" => self.description = v.text().into(),
                "duedate" => self.due = v.text().into(),
                "priority" => self.priority = v.get("name").text().into(),
                "parent" => self.parent = v.get("key").text().into(),
                "assignee" => self.assignee = v.get("accountId").text().into(),
                _ => {
                    let v = if let Json::Array(all) = v { all.iter().map(whole).collect() } else { whole(v) };
                    self.custom.insert(k.clone(), v);
                }
            }
        }
    }
}

fn reply(status: u16, v: Json) -> Response {
    Response::of(status, &v)
}

fn empty(status: u16) -> Response {
    Response::status(status).with("Content-Type", "application/json")
}

fn fail(status: u16, text: impl Into<Json>) -> Response {
    reply(status, map([("errorMessages", list([text.into()])), ("errors", map([]))]))
}

fn hidden() -> Response {
    fail(404, "Issue does not exist or you do not have permission to see it.")
}

/// One page of a list, from the parameter `startAt`.
fn paged(r: &Wire, name: &str, all: &[Json]) -> Response {
    let from = r.param("startAt").parse().unwrap_or(0).min(all.len());
    let to = all.len().min(from + PAGE);
    let page = list(all[from..to].iter().cloned());
    reply(200, map([(name, page), ("startAt", from.into()), ("maxResults", PAGE.into()), ("total", all.len().into()), ("isLast", (to == all.len()).into())]))
}

impl Handler for Server {
    fn handle(&self, r: &Wire) -> Response {
        self.state().answer(r)
    }
}

impl State {
    /// The moves from a status: id, name and target.
    fn transitions(&self, status: &str) -> Vec<[String; 3]> {
        let all = WORKFLOW.iter().find(|(s, _)| *s == status).map_or(&[][..], |(_, all)| all);
        let target = |[id, name, to]: &[&str; 3]| [id.to_string(), name.to_string(), self.redirect.get(*id).cloned().unwrap_or_else(|| to.to_string())];
        all.iter().map(target).filter(|t| !t[2].is_empty()).collect()
    }

    /// Shows an issue with its links.
    fn view(&self, key: &str, rich: bool) -> Json {
        let out = self.issues[key].view(key);
        let mut f = out.get("fields").clone();
        let mut links = vec![];
        for l in &self.links {
            let (side, other) = match key {
                _ if key == l.from => ("outwardIssue", &l.to),
                _ if key == l.to => ("inwardIssue", &l.from),
                _ => continue,
            };
            let t = LINK_TYPES.iter().find(|t| t[0] == l.kind).unwrap_or(&LINK_TYPES[0]);
            let i = &self.issues[other];
            let fields = map([("summary", (&i.summary).into()), ("status", named(&i.status))]);
            let kind = map([("id", t[0].into()), ("outward", t[1].into()), ("inward", t[2].into())]);
            links.push(map([("type", kind), (side, map([("key", other.into()), ("fields", fields)]))]));
        }
        f.set("issuelinks", Json::Array(links));
        if rich {
            for k in RICH_TEXT {
                if let Json::String(t) = f.get(k).clone() {
                    f.set(k, document(&t));
                }
            }
        }
        map([("key", key.into()), ("fields", f)])
    }

    fn answer(&mut self, r: &Wire) -> Response {
        let whole = r.plain_path();
        let Some((_, rest)) = whole.split_once("/rest/api/") else {
            return Response::status(200); // a page for the browser
        };
        let (version, path) = rest.split_once('/').unwrap_or((rest, ""));
        let write = !reads(&r.method, &format!("/rest/api/2/{path}")) && !reads(&r.method, &format!("/rest/api/3/{path}"));
        let (email, secret) = r.basic().unwrap_or_default();
        let who = secret.strip_prefix(TOKEN).unwrap_or("");
        let denied = |out: Response| out.with("X-Seraph-LoginReason", "AUTHENTICATED_FAILED");
        match who {
            _ if email != EMAIL || !ACCOUNTS.contains(&who) || who == "expired" => return denied(empty(401)),
            "silent" => return denied(reply(200, map([("issues", list([]))]))),
            "busy" if path != "myself" => return empty(429).with("Retry-After", "12").with("RateLimit-Reason", "jira-burst-based"),
            "down" if path != "myself" => return empty(503),
            "scoped" if write => return reply(401, map([("code", 401.into()), ("message", "Unauthorized; scope does not match".into())])),
            _ if write && self.fail_write != 0 => return fail(self.fail_write, "the fake refuses this write"),
            _ if write && self.drop => {
                self.writes += 1;
                return match path {
                    "issue" | "project" => reply(201, map([("key", "DEMO-1".into())])),
                    _ if path.ends_with("/comment") => reply(201, map([("id", "999".into())])),
                    _ => empty(204),
                };
            }
            _ => {}
        }
        if let Some(out) = self.manage(r, path, who).or_else(|| self.site(r, path, who, version == "3")) {
            return out;
        }
        self.issue(r, path, who, write, version == "3")
    }

    /// Answers the calls that change projects and custom fields, and the ones that read what they made.
    fn manage(&mut self, r: &Wire, path: &str, who: &str) -> Option<Response> {
        let write = r.method != "GET";
        let body = if write { r.json() } else { Json::Null };
        let part: Vec<&str> = path.split('/').collect();
        let admin = path == "project" || path == "field" || part[0] == "field" && write || part[0] == "project" && r.method == "DELETE";
        if write && admin && who != "full" {
            return Some(fail(403, "Only administrators can do this."));
        }
        match part[..] {
            ["search", "approximate-count"] => {
                let jql = body.get("jql").text().to_string();
                let n = self.issues.keys().filter(|k| jql.contains(&format!("\"{}\"", k.split('-').next().unwrap_or("")))).count();
                return Some(reply(200, map([("count", n.into())])));
            }
            ["project"] if write => {
                if ["leadAccountId", "projectTemplateKey", "projectTypeKey"].iter().any(|k| body.get(k).is_null()) {
                    return Some(fail(400, "A project needs a lead, a type and a template."));
                }
                let key = body.get("key").text().to_string();
                let mut body = body;
                body.set("id", "10100".into());
                body.set("lead", person("acc-ana"));
                self.made.insert(key.clone(), body);
                self.writes += 1;
                return Some(reply(201, map([("id", 10100.into()), ("key", key.into())])));
            }
            ["project", key, ref rest @ ..] if self.made.contains_key(key) => {
                if rest.len() == 1 {
                    let statuses = list([named("To Do"), named("Done")]);
                    return Some(reply(200, list([map([("name", "Task".into()), ("statuses", statuses)])])));
                }
                if r.method == "DELETE" {
                    if r.param("enableUndo") != "true" {
                        return Some(fail(400, "The fake deletes nothing for good."));
                    }
                    self.made.remove(key);
                    self.writes += 1;
                    return Some(empty(204));
                }
                let p = self.made.get_mut(key)?;
                for (k, v) in body.members() {
                    p.set(k, v.clone());
                }
                self.writes += usize::from(write);
                return Some(reply(200, p.clone()));
            }
            ["project", key, ..] if key != "DEMO" && key != "search" => return Some(fail(404, format!("No project could be found with key '{key}'."))),
            ["field"] if write => {
                let id = format!("customfield_{}", 10100 + self.fields.len());
                let kind = body.get("type").text().rsplit(':').next().unwrap_or("").to_string();
                self.fields.push(map([("id", (&id).into()), ("name", body.get("name").clone()), ("schema", schema_of(&kind))]));
                self.writes += 1;
                return Some(reply(201, map([("id", id.into())])));
            }
            ["field", "search"] => {
                let (project, id) = (r.param("projectIds"), r.param("id"));
                let fits = |f: &&Json| (project != "10000" || self.in_project.contains(f.get("id").text())) && (id.is_empty() || f.get("id").text() == id);
                let all: Vec<Json> = self.fields.iter().filter(fits).cloned().collect();
                return Some(paged(r, "values", &all));
            }
            ["field", "association"] => {
                for f in body.get("fields").list() {
                    let id = f.get("identifier").text();
                    if r.method == "PUT" {
                        self.in_project.insert(id.into());
                    } else {
                        self.in_project.remove(id);
                    }
                }
                self.writes += 1;
                return Some(empty(204));
            }
            ["field", id, "trash"] => {
                self.fields.retain(|f| f.get("id").text() != id);
                self.writes += 1;
                return Some(reply(200, map([])));
            }
            _ => {}
        }
        None
    }

    /// Answers the calls that are not about one issue.
    fn site(&mut self, r: &Wire, path: &str, who: &str, rich: bool) -> Option<Response> {
        let sees = who != "guest";
        Some(match path {
            "myself" => reply(200, map([("accountId", "acc-ana".into()), ("displayName", name_of("acc-ana").into()), ("accountType", "atlassian".into())])),
            "user" => match r.param("accountId") {
                id if !name_of(&id).is_empty() => reply(200, person(&id)),
                _ => fail(404, "Specified user does not exist or you do not have required permissions"),
            },
            "user/search" => {
                let q = r.param("query").to_lowercase();
                let user = |id: &str, name: &str, kind: &str, active: bool, email: String| {
                    let mut out = map([("accountId", id.into()), ("displayName", name.into()), ("accountType", kind.into()), ("active", active.into())]);
                    if !email.is_empty() {
                        out.set("emailAddress", email.into());
                    }
                    out
                };
                let people = PEOPLE.iter().map(|(id, name)| user(id, name, "atlassian", true, format!("{}@demo.example", id.trim_start_matches("acc-"))));
                // The last two accounts are no active people.
                let more = [user("acc-old", "Ben Old", "atlassian", false, String::new()), user("acc-app", "Ben Helper", "app", true, String::new())];
                // The guest may not browse users, and the service gives an empty list for that.
                let fits = |o: &Json| sees && (o.get("displayName").text().to_lowercase().starts_with(&q) || o.get("emailAddress").text().starts_with(&q));
                reply(200, people.chain(more).filter(fits).skip(r.param("startAt").parse().unwrap_or(0)).collect())
            }
            "field" => {
                let custom = CUSTOM.iter().map(|(id, name, kind, items)| map([("id", (*id).into()), ("name", (*name).into()), ("custom", true.into()), ("schema", schema(kind, items))]));
                let summary = map([("id", "summary".into()), ("name", "Summary".into()), ("custom", false.into()), ("schema", schema("string", ""))]);
                reply(200, [summary].into_iter().chain(custom).collect())
            }
            "permissions/project" => {
                let mut all = vec![];
                if who == "full" {
                    all.push(map([("id", 1.into()), ("key", "DEMO".into())]));
                    if !r.json().get("permissions").list().contains(&"ADMINISTER_PROJECTS".into()) {
                        all.push(map([("id", 2.into()), ("key", "LAB".into())]));
                    }
                }
                reply(200, map([("projects", Json::Array(all))]))
            }
            "project/search" => {
                let all = [("DEMO", "Demo project"), ("LAB", "Laboratory"), ("OLD", "Old project")].map(|(k, n)| map([("key", k.into()), ("name", n.into())]));
                paged(r, "values", if sees { &all } else { &[] })
            }
            "project/DEMO" | "project/DEMO/statuses" if !sees => fail(404, "No project could be found with key 'DEMO'."),
            "project/DEMO" => reply(
                200,
                map([
                    ("id", "10000".into()),
                    ("key", "DEMO".into()),
                    ("name", "Demo project".into()),
                    ("description", "Everything for the demo.".into()),
                    ("lead", person("acc-ben")),
                    ("projectTypeKey", "software".into()),
                    ("simplified", false.into()),
                ]),
            ),
            "project/DEMO/statuses" => {
                let statuses: Json = WORKFLOW.iter().map(|(s, _)| named(s)).collect();
                reply(200, ISSUE_TYPES.iter().map(|(_, n)| map([("name", (*n).into()), ("statuses", statuses.clone())])).collect())
            }
            "attachment/meta" => reply(200, map([("enabled", (self.upload_limit >= 0).into()), ("uploadLimit", self.upload_limit.max(0).into())])),
            "issueLinkType" => {
                let all = LINK_TYPES.iter().map(|t| map([("id", t[0].into()), ("name", t[1].into()), ("outward", t[1].into()), ("inward", t[2].into())]));
                reply(200, map([("issueLinkTypes", all.collect())]))
            }
            "issueLink" => {
                let v = r.json();
                let key = |side: &str| v.get(side).get("key").text().to_string();
                let (mut from, mut to) = (key("inwardIssue"), key("outwardIssue"));
                if who == "reader" || !sees || !self.issues.contains_key(&from) || !self.issues.contains_key(&to) {
                    return Some(hidden());
                }
                if self.reverse {
                    std::mem::swap(&mut from, &mut to);
                }
                self.links.push(LinkOf { kind: v.get("type").get("id").text().into(), from, to });
                self.writes += 1;
                empty(201)
            }
            "issue" => {
                if who == "reader" || !sees {
                    return Some(fail(400, "You do not have permission to create issues in this project."));
                }
                let mut fields = r.json().get("fields").clone();
                let id = fields.get("issuetype").get("id").text().to_string();
                let kind = ISSUE_TYPES.iter().find(|(i, _)| *i == id).map_or("", |(_, n)| n).to_string();
                let mut i = Issue { status: "To Do".into(), kind, labels: fields.get("labels").list().iter().map(|l| l.text().into()).collect(), ..Issue::default() };
                for k in ["project", "issuetype", "labels"] {
                    fields.remove(k);
                }
                i.set(&fields);
                let key = format!("DEMO-{}", self.issues.len() + 1);
                self.issues.insert(key.clone(), i);
                self.writes += 1;
                reply(201, map([("id", "1".into()), ("key", key.into())]))
            }
            "mypermissions" => {
                let (key, project) = (r.param("issueKey"), r.param("projectKey"));
                let key = self.moved.get(&key).cloned().unwrap_or(key);
                let no_issue = !key.is_empty() && (!sees || !self.issues.contains_key(&key));
                let no_project = !project.is_empty() && (!sees || project != "DEMO" && !self.made.contains_key(&project));
                if no_issue || no_project {
                    return Some(hidden());
                }
                let mut out = map([]);
                for p in r.param("permissions").split(',') {
                    out.set(p, map([("key", p.into()), ("havePermission", (sees && (who != "reader" || p == "BROWSE_PROJECTS")).into())]));
                }
                reply(200, map([("permissions", out)]))
            }
            "search/jql" => {
                let q = r.json();
                if !q.get("jql").text().contains("project = DEMO") {
                    return Some(fail(400, "Error in the JQL Query: the fake knows only: project = DEMO"));
                }
                let keys: Vec<&str> = ["DEMO-1", "DEMO-2"].into_iter().filter(|k| sees && self.issues.contains_key(*k)).collect();
                let from = q.get("nextPageToken").text().parse().unwrap_or(0).min(keys.len());
                let to = keys.len().min(from + q.get("maxResults").int().unwrap_or(0) as usize);
                let mut out = map([("issues", keys[from..to].iter().map(|k| self.view(k, rich)).collect())]);
                if to < keys.len() {
                    out.set("nextPageToken", to.to_string().into());
                }
                reply(200, out)
            }
            _ => {
                let rest = path.strip_prefix("issue/createmeta/DEMO/issuetypes").filter(|_| sees)?;
                match rest.strip_prefix('/') {
                    Some(kind) => paged(r, "fields", &create_fields(kind)),
                    None => paged(r, "issueTypes", &ISSUE_TYPES.map(|(id, n)| map([("id", id.into()), ("name", n.into()), ("subtask", (id == "3").into())]))),
                }
            }
        })
    }

    /// Answers the calls about one issue.
    fn issue(&mut self, r: &Wire, path: &str, who: &str, write: bool, rich: bool) -> Response {
        let rest = path.strip_prefix("issue/").unwrap_or("");
        let (key, sub) = rest.split_once('/').unwrap_or((rest, ""));
        let key = self.moved.get(key).cloned().unwrap_or_else(|| key.to_string());
        if who == "guest" || !self.issues.contains_key(&key) {
            return hidden();
        }
        if write && who == "reader" {
            return fail(400, "You do not have permission to change this issue.");
        }
        if !write && sub.is_empty() {
            return reply(200, self.view(&key, rich));
        }
        let writes = self.writes;
        let transitions = self.transitions(&self.issues[&key].status);
        let Some(i) = self.issues.get_mut(&key) else { return hidden() };
        let body = if write && sub != "attachments" { r.json() } else { Json::Null };
        const NOW: &str = "2030-01-02T12:00:00.000+0000";
        let out = match sub {
            "changelog" if !write => return paged(r, "values", &i.history),
            "comment" if !write => return paged(r, "comments", &i.comments.iter().rev().cloned().collect::<Vec<_>>()),
            "transitions" if !write => {
                let category = |to: &str| match to {
                    "To Do" => "new",
                    "Done" => "done",
                    _ => "indeterminate",
                };
                let expand = r.param("expand") == "transitions.fields";
                let show = |[id, name, to]: &[String; 3]| {
                    let mut fields = map([]);
                    for (f, title, needed) in move_fields(id).iter().filter(|_| expand) {
                        fields.set(f, map([("name", (*title).into()), ("required", (*needed).into()), ("hasDefaultValue", false.into())]));
                    }
                    let to = map([("name", to.into()), ("statusCategory", map([("key", category(to).into())]))]);
                    map([("id", id.into()), ("name", name.into()), ("fields", fields), ("to", to)])
                };
                return reply(200, map([("transitions", transitions.iter().filter(|_| who != "reader").map(show).collect())]));
            }
            _ if sub.starts_with("comment/") => {
                let id = &sub["comment/".len()..];
                let Some(c) = i.comments.iter_mut().find(|c| c.get("id").text() == id) else {
                    return fail(404, "Can not find a comment for the id.");
                };
                if !write {
                    return reply(200, c.clone());
                }
                c.set("body", body.get("body").clone());
                c.set("visibility", body.get("visibility").clone());
                reply(200, c.clone())
            }
            "attachments" => {
                if r.headers.get("X-Atlassian-Token") != "no-check" {
                    return fail(403, "XSRF check failed");
                }
                let Some((name, data)) = form_file(r) else {
                    return fail(400, "There is no part with the name file.");
                };
                let size = data.len();
                i.files.insert(name.clone(), data);
                reply(200, list([map([("id", (701 + writes).to_string().into()), ("filename", name.into()), ("size", size.into())])]))
            }
            "assignee" => {
                let to = body.get("accountId").text();
                i.history.push(history((9100 + writes).to_string(), "acc-ana", NOW, "assignee", "assignee", [name_of(&i.assignee), name_of(to)]));
                i.assignee = to.into();
                empty(204)
            }
            "comment" => {
                let c = comment((102 + writes).to_string(), "acc-ana", NOW, body.get("body").text());
                i.comments.push(c.clone());
                reply(201, c)
            }
            "transitions" => {
                let Some([id, _, to]) = transitions.iter().find(|t| t[0] == body.get("transition").get("id").text()) else {
                    return fail(400, "The transition is not valid for the status of the issue.");
                };
                let (known, given) = (move_fields(id), body.get("fields"));
                if let Some((f, ..)) = known.iter().find(|(f, _, needed)| *needed && given.get(f).is_null()) {
                    return fail(400, format!("{f} is required."));
                }
                if let Some((f, _)) = given.members().iter().find(|(f, _)| !known.iter().any(|(k, ..)| k == f)) {
                    return fail(400, format!("Field {f} cannot be set. It is not on the appropriate screen, or unknown."));
                }
                i.set(given);
                i.history.push(history((9100 + writes).to_string(), "acc-ana", NOW, "status", "status", [&i.status, to]));
                i.status = to.clone();
                empty(204)
            }
            _ => {
                i.set(body.get("fields"));
                for op in body.get("update").get("labels").list() {
                    let (add, remove) = (op.get("add").text(), op.get("remove").text());
                    if !add.is_empty() {
                        i.labels.push(add.into());
                    }
                    i.labels.retain(|l| l != remove);
                }
                empty(204)
            }
        };
        i.updated += 1;
        self.writes += 1;
        out
    }
}

/// The name and the text of the part `file` of a form.
fn form_file(r: &Wire) -> Option<(String, String)> {
    let mark = r.headers.get("Content-Type").split_once("boundary=")?.1;
    let text = String::from_utf8_lossy(&r.body).into_owned();
    let (head, rest) = text.split_once("\r\n\r\n")?;
    let data = rest.strip_suffix(&format!("\r\n--{mark}--\r\n"))?;
    let name = head.split_once("name=\"file\"; filename=\"")?.1.split_once("\"\r\n")?.0;
    let mut out = String::new();
    let mut chars = name.chars();
    while let Some(c) = chars.next() {
        out.push(if c == '\\' { chars.next()? } else { c });
    }
    Some((out, data.into()))
}
