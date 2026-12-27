//! The module of docket for Vikunja. It calls version 2 of the REST API and turns every answer into a value of docket or into a refusal.

mod errors;
#[cfg(feature = "fake")]
pub mod fake;
mod manage;
mod read;
mod text;
mod write;

use docket_base::http::{self, Body, Request, Response, Tracer, Transport};
use docket_base::json::{Mismatch, Value as Json};
use docket_base::text::or;
use docket_base::url::{self, Values};
use docket_base::{Ability, Account, Can, Code, Ctx, Refusal, Result, TokenSource};
use docket_core::{
    Attacher, CommentReader, Commenter, Creator, Editor, Fields, Finder, Info, Issue, Linker, Mover, Person, ProjectCreator, ProjectEditor, ProjectReader, ProjectRemover, Rights, Searcher,
    StatusEditor,
};
use errors::{explain, CHECK_TOKEN, READ_AGAIN};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard};

const SERVICE: &str = "vikunja";

/// Describes one server with one account. `address` and `token` are required.
#[derive(Clone, Default)]
pub struct Config {
    /// The address of the web page, such as `https://tasks.example.com`.
    pub address: String,
    /// An API token. It starts with `tk_`.
    pub token: Option<TokenSource>,
    /// The title of the board whose columns are the states of a task. Empty takes the first board of the project that people fill by hand.
    pub board: String,
    /// Replaces the network, for example with a fake service.
    pub transport: Option<Arc<dyn Transport>>,
    /// It is called after each request, for a person who looks for an error.
    pub trace: Option<Tracer>,
    /// Refuses every request that is not a read, before it leaves this program.
    pub read_only: bool,
}

/// A server of Vikunja.
pub struct Service {
    address: String,
    board: String,
    read_only: bool,
    api: http::Client,
    known: Mutex<Known>,
}

/// What the service reads once.
#[derive(Default)]
struct Known {
    me: Option<User>,
    scopes: Option<Scopes>,
    /// The keys of projects, for the links.
    keys: BTreeMap<i64, String>,
}

/// A number as the API uses it in a path.
fn id_form(s: &str) -> bool {
    s.len() <= 18 && !s.starts_with('0') && !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())
}

/// The number of a project stands in for an identifier that is empty or has another form.
fn project_form(s: &str) -> bool {
    let name = s.len() <= 10 && s.starts_with(|c: char| c.is_ascii_uppercase()) && s.bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_');
    name || id_form(s)
}

/// The project and the number of a key.
fn key_parts(s: &str) -> Option<(&str, &str)> {
    s.split_once('-').filter(|(project, index)| project_form(project) && id_form(index))
}

fn key_form(s: &str) -> Option<&str> {
    key_parts(s).map(|(project, _)| project)
}

fn label_form(s: &str) -> bool {
    let space = [' ', '\t', '\n', '\r', '\x0c'];
    !s.is_empty() && !s.starts_with(space) && !s.ends_with(space) && !s.contains('\n')
}

fn refuse(code: Code, tried: &str, cause: impl Into<String>, next: impl Into<String>) -> Refusal {
    docket_base::refuse(code, tried, cause, next).of(SERVICE)
}

type Read<T> = std::result::Result<T, Mismatch>;

struct Call {
    request: Request,
    /// The permission of the token that the call needs, as `GET /routes` names it.
    scope: &'static str,
    /// What a 403 or a 404 is about.
    about: String,
}

const TOKEN_TEST: &str = "/token/test";

fn get(tried: &str, path: &str, query: Values, scope: &'static str, about: &str) -> Call {
    let request = Request { tried: tried.into(), method: "GET", path: format!("/api/v2{path}"), query, ..Request::default() };
    Call { request, scope, about: about.into() }
}

fn send(method: &'static str, tried: &str, path: &str, body: Body, scope: &'static str, about: &str) -> Call {
    let mut r = get(tried, path, markdown(), scope, about);
    (r.request.method, r.request.body, r.request.write) = (method, body, true);
    r
}

/// Asks for texts as Markdown. Without it they are HTML.
fn markdown() -> Values {
    url::values([("format", "markdown")])
}

const PER_PAGE: &str = "50";

#[derive(Clone, Debug, Default)]
struct User {
    id: i64,
    username: String,
    name: String,
    owner: i64,
}

impl User {
    fn read(v: &Json) -> Read<User> {
        Ok(User { id: v.read_int("id")?, username: v.read_str("username")?, name: v.read_str("name")?, owner: v.read_int("bot_owner_id")? })
    }

    /// A user below a key, or None when the server names nobody.
    fn below(v: &Json, key: &str) -> Read<Option<User>> {
        let u = v.read_object(key)?;
        if u.is_null() {
            return Ok(None);
        }
        User::read(u).map(Some)
    }

    /// The user name is the id, because the search for people finds it exactly. There is no request for a user by the number.
    fn person(&self) -> Person {
        Person { id: self.username.clone(), name: or(&self.name, &self.username).into(), email: String::new() }
    }
}

/// The permissions of a token.
#[derive(Clone, Default)]
struct Scopes {
    all: BTreeMap<String, Vec<String>>,
    /// It is false when the server does not tell them.
    known: bool,
}

impl Scopes {
    fn read(v: &Json) -> Read<Scopes> {
        let groups = v.read_object("permissions")?;
        let all = groups.members().iter().map(|(name, _)| Ok((name.clone(), groups.read_strings(name)?))).collect::<Read<_>>()?;
        Ok(Scopes { all, known: !groups.is_null() })
    }

    fn has(&self, name: &str) -> bool {
        let (group, one) = name.split_once('.').unwrap_or((name, ""));
        self.all.get(group).is_some_and(|all| all.iter().any(|x| x == one))
    }
}

/// The permissions of the token for each ability. The number is the permission that the project must give: 1 to write, 2 to manage it.
const NEEDS: [(&str, i64, &[&str]); 15] = [
    ("show", 0, &["projects.tasks_by_index", "projects.read_one"]),
    ("search", 0, &["tasks.read_all", "projects.read_one"]),
    ("create", 1, &["tasks.create"]),
    ("comment", 1, &["tasks_comments.create", "tasks_comments.read_one"]),
    ("edit-comment", 1, &["tasks_comments.update", "tasks_comments.read_one"]),
    ("set", 1, &["tasks.update_bulk", "labels.read_all"]),
    ("assign", 1, &["tasks.update_bulk", "other.users"]),
    ("move", 1, &["projects.views_buckets", "projects.views_buckets_tasks_update"]),
    ("link", 1, &["tasks_relations.create"]),
    ("attach", 1, &["tasks_attachments.create"]),
    ("find-person", 0, &["other.users"]),
    ("create-project", 0, &["projects.create"]),
    ("edit-project", 1, &["projects.update"]),
    ("delete-project", 2, &["projects.delete", "projects.count"]),
    ("edit-statuses", 1, &["projects.views_buckets_create", "projects.views_buckets_update"]),
];

const LEVELS: [&str; 3] = ["", "write permission in the project", "admin permission in the project"];

impl Service {
    /// Makes no call.
    pub fn new(c: Config) -> Result<Service> {
        let address = c.address.trim_end_matches('/').to_string();
        if c.token.is_none() {
            return Err(refuse(Code::TokenMissing, "make a Vikunja client", "no token source was given", "set Config.token").into());
        }
        let api = http::Client::new(http::Config { service: SERVICE.into(), address: address.clone(), token: c.token, trace: c.trace, transport: c.transport, ..http::Config::default() })?;
        Ok(Service { address, board: c.board, read_only: c.read_only, api, known: Mutex::default() })
    }

    fn known(&self) -> MutexGuard<'_, Known> {
        self.known.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Sends a request whose answer has nothing to read.
    fn run(&self, ctx: &Ctx, r: &Call) -> Result<Response> {
        if self.read_only && r.request.write {
            return Err(docket_core::read_only(SERVICE, &r.request.tried));
        }
        let resp = self.api.call(ctx, &r.request)?;
        if resp.status == 401 && !r.request.path.ends_with(TOKEN_TEST) {
            // A token without the scope gets the same answer as a wrong token. Only this call tells them apart.
            if self.token_scopes(ctx).is_ok_and(|have| have.known && !have.has(r.scope)) {
                let next = "make a token with this permission under Settings, API Tokens";
                let mut x = refuse(Code::MissingPermission, &r.request.tried, "the token does not have the permission for this call", next).missing(vec![r.scope.into()]);
                x.http_status = resp.status;
                return Err(x.into());
            }
        }
        match explain(r, &resp) {
            Some(x) => Err(x.into()),
            None => Ok(resp),
        }
    }

    /// Sends a request and reads the answer into a value.
    fn call<T>(&self, ctx: &Ctx, r: &Call, read: impl Fn(&Json) -> Read<T>) -> Result<T> {
        let resp = self.run(ctx, r)?;
        resp.json().and_then(|v| read(v.object()?)).map_err(|e| {
            let (code, next) = if r.request.write { (Code::OutcomeUnknown, READ_AGAIN) } else { (Code::ServiceUnavailable, "check the address, and that the server is Vikunja 2.9 or later") };
            let mut x = refuse(code, &r.request.tried, e.cause("the answer is not an answer of version 2 of the API"), next);
            x.http_status = resp.status;
            x.into()
        })
    }

    /// Reads a list to its end, or until it has `enough` entries. The second value says that there are more.
    fn pages<T>(&self, ctx: &Ctx, mut r: Call, enough: usize, read: fn(&Json) -> Read<T>) -> Result<(Vec<T>, bool)> {
        let mut list = Vec::new();
        r.request.query.insert("per_page".into(), vec![PER_PAGE.into()]);
        let mut page = 1;
        loop {
            r.request.query.insert("page".into(), vec![page.to_string()]);
            let (items, count) = self.call(ctx, &r, |v| {
                // The server is written in Go and can give null for an empty list, but the key is always there.
                v.need("items")?;
                Ok((v.read_list("items")?.iter().map(read).collect::<Read<Vec<T>>>()?, v.read_int("total_pages")?))
            })?;
            let last = page >= count || items.is_empty();
            list.extend(items);
            if last || list.len() >= enough {
                return Ok((list, !last));
            }
            page += 1;
        }
    }

    fn me(&self, ctx: &Ctx) -> Result<User> {
        if let Some(me) = &self.known().me {
            return Ok(me.clone());
        }
        let tried = "find out whose token this is";
        let me = self.call(ctx, &get(tried, "/user", Values::new(), "other.user", ""), User::read)?;
        if me.username.is_empty() {
            return Err(refuse(Code::TokenRejected, tried, "Vikunja gave no account for this token", CHECK_TOKEN).into());
        }
        self.known().me = Some(me.clone());
        Ok(me)
    }

    fn token_scopes(&self, ctx: &Ctx) -> Result<Scopes> {
        if let Some(have) = &self.known().scopes {
            return Ok(have.clone());
        }
        let have = self.call(ctx, &get("read the permissions of the token", TOKEN_TEST, Values::new(), "", ""), Scopes::read)?;
        self.known().scopes = Some(have.clone());
        Ok(have)
    }
}

impl docket_core::Service for Service {
    fn info(&self) -> Info {
        Info {
            name: SERVICE,
            title: "Vikunja",
            key: (key_form, "GARDEN-1"),
            project: (project_form, "GARDEN"),
            label: (label_form, "needs docs"),
            fields: write::fields(),
            query: "done = false && priority >= 3",
            settings: self.board.clone(),
            lacks: vec![("changelog", "Vikunja keeps no history of a task"), ("edit-fields", "Vikunja has no custom fields")],
        }
    }

    fn account(&self, ctx: &Ctx) -> Result<Account> {
        let me = self.me(ctx)?;
        let p = me.person();
        Ok(Account { id: p.id, name: p.name, kind: if me.owner == 0 { "user" } else { "bot" }.into(), site: self.address.clone() })
    }

    /// Both the token and the project must allow an action.
    fn rights(&self, ctx: &Ctx, project: &str, key: &str) -> Result<Rights> {
        let have = self.token_scopes(ctx)?;
        let permission = if !key.is_empty() {
            Some(self.task(ctx, &format!("read the permissions of this account for {key}"), key)?.permission)
        } else if !project.is_empty() {
            self.project_of(ctx, &format!("read the permissions of this account in the project {project}"), project)?.permission
        } else {
            None
        };
        let permission = permission.filter(|p| *p >= 0);
        let mut out = Rights::default();
        for (name, level, scopes) in NEEDS {
            let mut a = Ability::new(name, Can::Yes);
            for x in scopes.iter().map(|x| x.to_string()) {
                if !have.known {
                    (a.can, a.note) = (Can::Unknown, "(the server does not tell the permissions of this token)".into());
                } else if !have.has(&x) {
                    a.missing.push(x);
                } else if !out.granted.contains(&x) {
                    out.granted.push(x);
                }
            }
            if permission.is_some_and(|p| p < level) {
                a.missing.push(LEVELS[level as usize].into());
            }
            if !a.missing.is_empty() {
                (a.can, a.note) = (Can::No, String::new());
            } else if level > 0 && permission.is_none() && a.can == Can::Yes {
                (a.can, a.note) = (Can::Partly, "(in projects that you own or that are shared with you for writing; name a project to be sure)".into());
            }
            out.abilities.push(a);
        }
        out.granted.sort();
        Ok(out)
    }

    fn issue(&self, ctx: &Ctx, key: &str) -> Result<Issue> {
        self.read_issue(ctx, key)
    }

    fn endpoint(&self) -> String {
        self.address.clone()
    }

    fn projects(&self) -> Option<&dyn ProjectReader> {
        Some(self)
    }
    fn searcher(&self) -> Option<&dyn Searcher> {
        Some(self)
    }
    fn comments(&self) -> Option<&dyn CommentReader> {
        Some(self)
    }
    fn commenter(&self) -> Option<&dyn Commenter> {
        Some(self)
    }
    fn editor(&self) -> Option<&dyn Editor> {
        Some(self)
    }
    fn mover(&self) -> Option<&dyn Mover> {
        Some(self)
    }
    fn creator(&self) -> Option<&dyn Creator> {
        Some(self)
    }
    fn linker(&self) -> Option<&dyn Linker> {
        Some(self)
    }
    fn attacher(&self) -> Option<&dyn Attacher> {
        Some(self)
    }
    fn finder(&self) -> Option<&dyn Finder> {
        Some(self)
    }
    fn project_creator(&self) -> Option<&dyn ProjectCreator> {
        Some(self)
    }
    fn project_editor(&self) -> Option<&dyn ProjectEditor> {
        Some(self)
    }
    fn project_remover(&self) -> Option<&dyn ProjectRemover> {
        Some(self)
    }
    fn status_editor(&self) -> Option<&dyn StatusEditor> {
        Some(self)
    }

    fn same_text(&self, a: &str, b: &str) -> bool {
        text::same_text(a, b)
    }

    fn check_values(&self, set: &Fields) -> Result<()> {
        write::check_values(set)
    }
}
