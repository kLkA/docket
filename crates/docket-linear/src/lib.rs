//! The module of docket for Linear. It calls the GraphQL API and turns every answer into a value of docket or into a refusal.
//!
//! The module was built from the public documentation of Linear. It was not yet tried on a real workspace.

mod errors;
#[cfg(feature = "fake")]
pub mod fake;
mod history;
mod manage;
mod media;
mod read;
mod write;

use docket_base::http::{self, Body, Request, Sign, Tracer, Transport};
use docket_base::json::{self, Mismatch, Value as Json};
use docket_base::text::{or, quote, same_letters};
use docket_base::{refuse, Ability, Account, Can, Code, Ctx, Refusal, Result, TokenSource};
use docket_core::{Fields, Info, Issue, Item, Person, Rights};
use errors::{explain, Answer, CHECK_TOKEN, READ_AGAIN};
use read::Team;
use std::sync::{Arc, Mutex};

const SERVICE: &str = "linear";

/// The address of the API for every workspace.
pub const API_URL: &str = "https://api.linear.app";

/// One workspace with one account. The address and the token are required.
#[derive(Clone, Default)]
pub struct Config {
    /// The address of the workspace, such as `https://linear.app/example`.
    pub address: String,
    /// A personal API key.
    pub token: Option<TokenSource>,
    /// The token is an access token of OAuth. Linear wants it in another form than an API key.
    pub oauth: bool,
    /// The permissions that somebody chose for the API key; see [`PERMISSIONS`]. The API does not tell them. Empty means that nobody knows
    /// them, and then each plan of a write has a warning.
    pub permissions: Vec<String>,
    /// Another address of the API, for a test. Empty is [`API_URL`].
    pub api_url: String,
    /// Replaces the network.
    pub transport: Option<Arc<dyn Transport>>,
    /// It is called after each request, for a person who looks for an error.
    pub trace: Option<Tracer>,
    /// Refuses every request that is not a read, before it leaves this program.
    pub read_only: bool,
}

const FULL: &str = "full";
const READ: &str = "read";
const WRITE: &str = "write";
const ADMIN: &str = "admin";
const ISSUES: &str = "issues:create";
const COMMENTS: &str = "comments:create";

/// The names for [`Config::permissions`]. `full` is a key with full access.
pub const PERMISSIONS: [&str; 6] = [FULL, READ, WRITE, ADMIN, ISSUES, COMMENTS];

/// A workspace of Linear. Several threads can use it.
pub struct Service {
    cfg: Config,
    workspace: String,
    api: http::Client,
    me: Mutex<Option<Viewer>>,
}

fn refusal(code: Code, tried: &str, cause: impl Into<String>, next: impl Into<String>) -> Refusal {
    refuse(code, tried, cause, next).of(SERVICE)
}

/// The name of the workspace in `https://linear.app/<name>`.
fn workspace(address: &str) -> Option<&str> {
    let name = address.strip_prefix("https://linear.app/")?;
    let fits = name.starts_with(|c: char| c.is_ascii_alphanumeric()) && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-');
    fits.then_some(name)
}

fn is_team(key: &str) -> bool {
    key.starts_with(|c: char| c.is_ascii_uppercase()) && key.bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
}

/// The key of the team in the key of an issue.
fn team_of(key: &str) -> Option<&str> {
    let (team, number) = key.split_once('-')?;
    let numbered = (1..=9).contains(&number.len()) && !number.starts_with('0') && number.bytes().all(|b| b.is_ascii_digit());
    (is_team(team) && numbered).then_some(team)
}

fn is_label(name: &str) -> bool {
    let space = |c: char| matches!(c, ' ' | '\t' | '\n' | '\x0c' | '\r');
    !name.is_empty() && !name.starts_with(space) && !name.ends_with(space) && !name.contains('\n')
}

/// Says if a text is an id of Linear.
fn is_id(id: &str) -> bool {
    let parts: Vec<&str> = id.split('-').collect();
    parts.iter().map(|p| p.len()).eq([8, 4, 4, 4, 12]) && parts.iter().all(|p| p.bytes().all(|b| b.is_ascii_hexdigit()))
}

impl Service {
    /// Makes no call.
    pub fn new(mut cfg: Config) -> Result<Service> {
        const TRIED: &str = "make a Linear client";
        cfg.address.truncate(cfg.address.trim_end_matches('/').len());
        if cfg.token.is_none() {
            return Err(refusal(Code::TokenMissing, TRIED, "no token source was given", "set Config.token").into());
        }
        let Some(workspace) = workspace(&cfg.address).map(str::to_string) else {
            let next = "give the first part of the address that you see in the browser, such as https://linear.app/example";
            return Err(refusal(Code::InvalidInput, TRIED, "this is not the address of a workspace", next).into());
        };
        if let Some(p) = cfg.permissions.iter().find(|p| !PERMISSIONS.contains(&p.as_str())) {
            let next = format!("use one or more of: {}", PERMISSIONS.join(", "));
            return Err(refusal(Code::InvalidInput, TRIED, format!("an API key has no permission {}", quote(p)), next).into());
        }
        if cfg.api_url.is_empty() {
            cfg.api_url = API_URL.into();
        }
        let api = http::Client::new(http::Config {
            service: SERVICE.into(),
            address: cfg.api_url.clone(),
            token: cfg.token.clone(),
            sign: if cfg.oauth { Sign::Bearer } else { Sign::Plain },
            trace: cfg.trace.clone(),
            transport: cfg.transport.clone(),
        })?;
        Ok(Service { cfg, workspace, api, me: Mutex::new(None) })
    }

    /// Sends an operation and reads its answer. `fields` are the first fields of the operation, and each of them must be in the answer. `read`
    /// gets the part `data`.
    fn call<T>(&self, ctx: &Ctx, o: &Operation, fields: &[&str], read: impl FnOnce(&Json) -> Read<T>) -> Result<T> {
        if self.cfg.read_only && o.writes() {
            return Err(docket_core::read_only(SERVICE, &o.tried));
        }
        let vars = Json::Object(o.vars.iter().map(|(k, v)| (k.to_string(), v.clone())).collect()).canonical();
        let mut body = json::map([("query", (&o.text).into())]);
        if !o.vars.is_empty() {
            body.set("variables", vars);
        }
        // Every request has one path. The part after # is not sent, and a trace shows it.
        let path = format!("/graphql#{}", o.name());
        let resp = self.api.call(ctx, &Request { tried: o.tried.clone(), method: "POST", path, body: Body::Json(body), write: o.writes(), ..Request::default() })?;
        let a = Answer::read(&resp);
        if let Some(x) = explain(o, fields[0], &resp, &a) {
            return Err(x.into());
        }
        let there = fields.iter().try_for_each(|f| a.data.need(f).map(|_| ()));
        there.and_then(|_| read(&a.data)).map_err(|e| other_form(o, resp.status, &e).into())
    }

    /// Sends a write whose answer has nothing to read.
    fn change(&self, ctx: &Ctx, o: &Operation, field: &str) -> Result<()> {
        self.call(ctx, o, &[field], |_| Ok(()))
    }

    /// Reads a list that is the first field of a query. The query takes the variable `$after`.
    fn pages<T>(&self, ctx: &Ctx, o: &Operation, field: &str, item: fn(&Json) -> Read<T>, enough: &dyn Fn(usize) -> bool) -> Result<(Vec<T>, bool)> {
        let next = |after: &str| {
            let o = o.clone();
            let o = if after.is_empty() { o } else { o.var("after", after) };
            self.call(ctx, &o, &[field], |data| List::read(data, field, item))
        };
        follow(&o.tried, next("")?, &next, enough)
    }

    /// Reads the pages of a list inside an issue. `first` is the page that is there already.
    fn part<T>(&self, ctx: &Ctx, tried: &str, key: &str, p: &Part<T>, first: List<T>, enough: &dyn Fn(usize) -> bool) -> Result<(Vec<T>, bool)> {
        let text = format!("query IssuePart($id: String!, $after: String) {{ issue(id: $id) {{ {}(first: 100, after: $after) {{ nodes {{ {} }}{PAGE_INFO} }} }} }}", p.field, p.nodes);
        let next = |after: &str| {
            let o = Operation::new(tried, text.as_str()).var("id", key).about(key);
            let o = if after.is_empty() { o } else { o.var("after", after) };
            self.call(ctx, &o, &["issue"], |data| List::read(data.get("issue"), p.field, p.item))
        };
        follow(tried, first, &next, enough)
    }

    /// Reads the account of the token, and refuses a token of another workspace. A key belongs to one workspace, and all of them have one
    /// address for the API, so only this shows a mistake.
    fn viewer(&self, ctx: &Ctx) -> Result<Viewer> {
        if let Some(me) = &*self.me.lock().unwrap_or_else(|e| e.into_inner()) {
            return Ok(me.clone());
        }
        const TRIED: &str = "find out whose token this is";
        let o = Operation::new(TRIED, format!("query Viewer {{ viewer {{ {USER_FIELDS} app admin owner guest }} organization {{ urlKey }} }}"));
        let (me, key) = self.call(ctx, &o, &["viewer", "organization"], |data| {
            let me = maybe(data, "viewer", |v| Ok(Viewer { user: User::read(v)?, app: v.read_bool("app")?, manages: v.read_bool("admin")? || v.read_bool("owner")? }))?;
            Ok((me, must(data.get("organization"), "urlKey")?))
        })?;
        let Some(me) = me else {
            return Err(refusal(Code::TokenRejected, TRIED, "Linear gave no account for this token", CHECK_TOKEN).into());
        };
        if !same_letters(&key, &self.workspace) {
            let cause = format!("the token belongs to the workspace {key}, and the address names {}", self.workspace);
            let next = format!("use the address https://linear.app/{key}, or a token of the other workspace");
            return Err(refusal(Code::InvalidInput, TRIED, cause, next).into());
        }
        *self.me.lock().unwrap_or_else(|e| e.into_inner()) = Some(me.clone());
        Ok(me)
    }

    /// Says if the API key has one of these permissions, when somebody named them.
    fn may(&self, permissions: &[&str]) -> Can {
        let own = &self.cfg.permissions;
        if own.is_empty() {
            Can::Unknown
        } else if own.iter().any(|p| p == FULL || permissions.contains(&p.as_str())) {
            Can::Yes
        } else {
            Can::No
        }
    }

    /// Says if the account may change the settings of a team.
    fn administers(&self, ctx: &Ctx, me: &Viewer, t: &Team) -> Result<bool> {
        if me.manages {
            return Ok(true);
        }
        let o = Operation::new(
            format!("read what this account may do in the team {}", t.key),
            format!("query AdministrableTeam($key: String!, $after: String) {{ administrableTeams(first: 50, after: $after, filter: {{ key: {{ eq: $key }} }}) {{ nodes {{ id }}{PAGE_INFO} }} }}"),
        );
        let (all, _) = self.pages(ctx, &o.var("key", &t.key), "administrableTeams", |v| must(v, "id"), &never)?;
        Ok(all.contains(&t.id))
    }
}

type Read<T> = std::result::Result<T, Mismatch>;

/// One query or one mutation.
#[derive(Clone)]
struct Operation {
    tried: String,
    /// The document. It starts with "query Name" or "mutation Name".
    text: String,
    vars: Vec<(&'static str, Json)>,
    /// What the read looks for. Linear does not say if it is hidden or missing.
    about: String,
    /// The person wrote a part of the variables, so an error in them is a wrong input.
    input: bool,
}

impl Operation {
    fn new(tried: impl Into<String>, text: impl Into<String>) -> Operation {
        Operation { tried: tried.into(), text: text.into(), vars: vec![], about: String::new(), input: false }
    }

    fn var(mut self, name: &'static str, value: impl Into<Json>) -> Operation {
        self.vars.push((name, value.into()));
        self
    }

    fn about(mut self, what: impl Into<String>) -> Operation {
        self.about = what.into();
        self
    }

    fn writes(&self) -> bool {
        self.text.starts_with("mutation ")
    }

    fn name(&self) -> &str {
        self.text.split([' ', '(', '{']).nth(1).unwrap_or("")
    }
}

/// The refusal for an answer that docket cannot read.
fn other_form(o: &Operation, status: u16, e: &Mismatch) -> Refusal {
    let (code, next) = if o.writes() { (Code::OutcomeUnknown, READ_AGAIN) } else { (Code::ServiceUnavailable, "try again later; when it stays, docket needs a newer version") };
    let mut x = refusal(code, &o.tried, e.cause("the answer has another form than the documentation says"), next);
    x.http_status = status;
    x
}

/// A connection of Linear: one page of a list.
struct List<T> {
    nodes: Vec<T>,
    more: bool,
    end: String,
}

const PAGE_INFO: &str = " pageInfo { hasNextPage endCursor }";

impl<T> List<T> {
    fn read(v: &Json, field: &str, item: fn(&Json) -> Read<T>) -> Read<List<T>> {
        let p = v.need(field)?.read_object("pageInfo")?;
        p.need("hasNextPage")?;
        Ok(List { nodes: nodes(v, field, item)?, more: p.read_bool("hasNextPage")?, end: p.read_str("endCursor")? })
    }

    /// A whole list without entries.
    fn none() -> List<T> {
        List { nodes: vec![], more: false, end: String::new() }
    }

    /// Makes [`follow`] read the first page too.
    fn start() -> List<T> {
        List { nodes: vec![], more: true, end: String::new() }
    }
}

/// Reads the entries of a connection. A connection without its list is no empty one.
fn nodes<T>(v: &Json, field: &str, item: fn(&Json) -> Read<T>) -> Read<Vec<T>> {
    v.need(field)?.need_list("nodes")?.iter().map(item).collect()
}

/// A text that every answer has, such as a key or an id.
fn must(v: &Json, key: &str) -> Read<String> {
    let text = v.read_str(key)?;
    if text.is_empty() {
        return Err(Mismatch::lacks(key));
    }
    Ok(text)
}

/// A list inside an issue, with the fields of its entries and the way to read one.
struct Part<T> {
    field: &'static str,
    nodes: &'static str,
    item: fn(&Json) -> Read<T>,
}

fn never(_: usize) -> bool {
    false
}

/// Reads the pages after the first one, until `enough` returns true for the number of entries. `next` reads the page after a cursor.
fn follow<T>(tried: &str, first: List<T>, next: &dyn Fn(&str) -> Result<List<T>>, enough: &dyn Fn(usize) -> bool) -> Result<(Vec<T>, bool)> {
    let List { nodes: mut all, mut more, mut end } = first;
    while more {
        if enough(all.len()) {
            return Ok((all, true));
        }
        let l = next(&end)?;
        if l.more && (l.end.is_empty() || l.end == end) {
            return Err(refusal(Code::ServiceUnavailable, tried, "Linear says that there is a next page, and it gives no new place to read from", "try again later").into());
        }
        all.extend(l.nodes);
        (more, end) = (l.more, l.end);
    }
    Ok((all, false))
}

/// Reads an object that can be missing.
fn maybe<T>(v: &Json, key: &str, read: fn(&Json) -> Read<T>) -> Read<Option<T>> {
    let inner = v.read_object(key)?;
    if inner.is_null() {
        Ok(None)
    } else {
        read(inner).map(Some)
    }
}

fn maybe_number(v: &Json, key: &str) -> Read<Option<f64>> {
    let n = v.read_number(key)?;
    Ok((!v.get(key).is_null()).then_some(n))
}

#[derive(Clone, Default)]
struct User {
    id: String,
    name: String,
    /// The user name. It is unique in a workspace.
    display: String,
    email: String,
}

const USER_FIELDS: &str = "id name displayName email";

impl User {
    fn read(v: &Json) -> Read<User> {
        Ok(User { id: must(v, "id")?, name: v.read_str("name")?, display: v.read_str("displayName")?, email: v.read_str("email")? })
    }

    fn name(&self) -> &str {
        or(&self.name, &self.display)
    }

    fn person(&self) -> Person {
        Person { id: self.id.clone(), name: self.name().into(), email: self.email.clone() }
    }

    fn item(&self) -> Item {
        Item { id: self.id.clone(), text: self.name().into() }
    }
}

#[derive(Clone)]
struct Viewer {
    user: User,
    app: bool,
    /// An admin or an owner of the workspace.
    manages: bool,
}

/// What an ability needs.
struct Need {
    name: &'static str,
    /// The permissions of a key that are enough, each one alone. A read needs none of them.
    enough: &'static [&'static str],
    /// A permission of which the documentation does not say if it is enough.
    maybe: &'static str,
    /// The ability changes a team and not an issue.
    team: bool,
}

const fn need(name: &'static str, enough: &'static [&'static str], maybe: &'static str, team: bool) -> Need {
    Need { name, enough, maybe, team }
}

const NEEDS: [Need; 16] = [
    need("show", &[], "", false),
    need("search", &[], "", false),
    need("changelog", &[], "", false),
    need("find-person", &[], "", false),
    need("create", &[WRITE, ISSUES], "", false),
    need("set", &[WRITE, ISSUES], "", false),
    need("assign", &[WRITE, ISSUES], "", false),
    need("move", &[WRITE, ISSUES], "", false),
    need("attach", &[WRITE, ISSUES], "", false),
    need("link", &[WRITE], ISSUES, false),
    need("comment", &[WRITE, COMMENTS], "", false),
    need("edit-comment", &[WRITE], "", false),
    need("create-project", &[ADMIN], WRITE, true),
    need("edit-project", &[ADMIN], WRITE, true),
    need("delete-project", &[ADMIN], WRITE, true),
    need("edit-statuses", &[ADMIN], WRITE, true),
];

impl docket_core::Service for Service {
    fn info(&self) -> Info {
        Info {
            name: SERVICE,
            title: "Linear",
            key: (team_of, "GARDEN-1"),
            project: (is_team, "GARDEN"),
            label: (is_label, "needs docs"),
            fields: write::fields(),
            query: read::EXAMPLE,
            settings: String::new(),
            lacks: vec![("edit-fields", "Linear has no custom fields")],
        }
    }

    fn account(&self, ctx: &Ctx) -> Result<Account> {
        let me = self.viewer(ctx)?;
        let kind = if me.app { "app" } else { "user" };
        Ok(Account { id: me.user.id.clone(), name: me.user.name().into(), kind: kind.into(), site: self.cfg.address.clone() })
    }

    /// The API tells what a person may do with the settings of a team, and it does not tell the permissions of an API key.
    fn rights(&self, ctx: &Ctx, project: &str, key: &str) -> Result<Rights> {
        let me = self.viewer(ctx)?;
        let mut closed = "";
        let team = if !key.is_empty() {
            let i = self.raw(ctx, &format!("read what this account may do with {key}"), key)?;
            if !i.archived.is_empty() {
                closed = "an issue that is not in the archive";
            }
            Some(i.team)
        } else if !project.is_empty() {
            Some(self.team(ctx, &format!("read what this account may do in the team {project}"), project)?.team)
        } else {
            None
        };
        if team.as_ref().is_some_and(|t| !t.retired.is_empty()) {
            closed = "a team that is not retired";
        }
        let settings = match &team {
            Some(t) if key.is_empty() => self.administers(ctx, &me, t)?,
            _ => false,
        };
        let ability = |n: &Need| {
            let mut a = Ability { name: n.name.into(), can: Can::Yes, missing: vec![], note: String::new() };
            if !n.enough.is_empty() {
                a.can = self.may(n.enough);
                match a.can {
                    Can::Unknown => a.note = "(the API does not tell the permissions of a key; name them at the login with --option permissions=...)".into(),
                    Can::No if !n.maybe.is_empty() && self.may(&[n.maybe]) == Can::Yes => {
                        (a.can, a.note) = (Can::Unknown, format!("(the documentation does not say if the permission {} is enough)", n.maybe));
                    }
                    Can::No => a.missing.push(format!("{} (permission of the API key)", n.enough[0])),
                    _ => {}
                }
                if !closed.is_empty() {
                    a.missing.push(closed.into());
                }
            }
            match n.name {
                "edit-project" | "edit-statuses" if team.is_some() && !settings => a.missing.push("team owner, or the right to change the settings of the team".into()),
                "delete-project" if !me.manages && team.as_ref().is_some_and(|t| !t.owned) => a.missing.push("team owner or workspace admin".into()),
                "create-project" if !me.manages && a.can == Can::Yes => (a.can, a.note) = (Can::Unknown, "(an admin can allow this only to admins)".into()),
                _ => {}
            }
            if !a.missing.is_empty() {
                (a.can, a.note) = (Can::No, String::new());
            } else if n.team && n.name != "create-project" && team.is_none() && a.can == Can::Yes {
                (a.can, a.note) = (Can::Partly, "(in teams whose settings you may change; name one to be sure)".into());
            }
            a
        };
        Ok(Rights { granted: self.cfg.permissions.clone(), abilities: NEEDS.iter().map(ability).collect() })
    }

    fn issue(&self, ctx: &Ctx, key: &str) -> Result<Issue> {
        Ok(self.raw(ctx, &format!("read the issue {key}"), key)?.issue())
    }

    fn endpoint(&self) -> String {
        self.cfg.api_url.clone()
    }

    fn check_values(&self, set: &Fields) -> Result<()> {
        write::check_values(set)
    }

    fn projects(&self) -> Option<&dyn docket_core::ProjectReader> {
        Some(self)
    }
    fn searcher(&self) -> Option<&dyn docket_core::Searcher> {
        Some(self)
    }
    fn comments(&self) -> Option<&dyn docket_core::CommentReader> {
        Some(self)
    }
    fn commenter(&self) -> Option<&dyn docket_core::Commenter> {
        Some(self)
    }
    fn editor(&self) -> Option<&dyn docket_core::Editor> {
        Some(self)
    }
    fn mover(&self) -> Option<&dyn docket_core::Mover> {
        Some(self)
    }
    fn creator(&self) -> Option<&dyn docket_core::Creator> {
        Some(self)
    }
    fn linker(&self) -> Option<&dyn docket_core::Linker> {
        Some(self)
    }
    fn attacher(&self) -> Option<&dyn docket_core::Attacher> {
        Some(self)
    }
    fn historian(&self) -> Option<&dyn docket_core::Historian> {
        Some(self)
    }
    fn finder(&self) -> Option<&dyn docket_core::Finder> {
        Some(self)
    }
    fn project_creator(&self) -> Option<&dyn docket_core::ProjectCreator> {
        Some(self)
    }
    fn project_editor(&self) -> Option<&dyn docket_core::ProjectEditor> {
        Some(self)
    }
    fn project_remover(&self) -> Option<&dyn docket_core::ProjectRemover> {
        Some(self)
    }
    fn status_editor(&self) -> Option<&dyn docket_core::StatusEditor> {
        Some(self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn forms() {
        assert_eq!(team_of("GARDEN-1"), Some("GARDEN"));
        assert_eq!(team_of("A2-123456789"), Some("A2"));
        for bad in ["", "GARDEN", "garden-1", "GARDEN-0", "GARDEN-01", "GARDEN-1234567890", "GARDEN-1\n", "2A-1", "-1", "GARDEN-", "GARDEN-1-2", "GARDEN-1a"] {
            assert_eq!(team_of(bad), None, "{bad:?}");
        }
        assert!(is_team("A2") && !is_team("") && !is_team("2A") && !is_team("Ab"));
        assert!(is_label("x") && is_label("needs docs") && is_label("ü"));
        for bad in ["", " ", " x", "x ", "x\ny", "x\n"] {
            assert!(!is_label(bad), "{bad:?}");
        }
        assert!(is_id("00000000-0000-4000-8000-00000000000F"));
        for bad in ["", "41", "00000000-0000-4000-8000-00000000000g", "00000000-0000-4000-8000-000000000001-", "000000000000-4000-8000-000000000001"] {
            assert!(!is_id(bad), "{bad:?}");
        }
    }

    #[test]
    fn the_name_of_an_operation() {
        for text in ["query Viewer { viewer { id } }", "query Viewer($a: String) { viewer { id } }"] {
            assert_eq!(Operation::new("", text).name(), "Viewer");
        }
    }
}
