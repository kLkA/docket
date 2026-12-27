//! The module of docket for Jira Cloud. It calls the REST API and turns every answer into a value of docket or into a refusal.

mod errors;
#[cfg(feature = "fake")]
pub mod fake;
mod fields;
mod manage;
mod names;
mod projects;
mod read;
#[cfg(test)]
mod tests;
mod write;

pub use fields::{load_fields, parse_fields, Field, Fields};
pub use names::{SiteField, SiteFields};

use docket_base::http::{self, Body, Request, Sign, Tracer, Transport};
use docket_base::json::{Mismatch, Value as Json};
use docket_base::text::or;
use docket_base::url::{escape_path, values, Values};
use docket_base::{refuse, Ability, Account, Can, Code, Ctx, Refusal, Result, TokenSource};
use docket_core::{self as core, Info, Issue, Rights};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

const SERVICE: &str = "jira";

/// Describes one site with one account. `site` and `token` are needed.
#[derive(Clone, Default)]
pub struct Config {
    /// The address of the site, such as `https://example.atlassian.net`.
    pub site: String,
    /// The address for the calls. Empty means `site`. A token with scopes needs the address
    /// `https://api.atlassian.com/ex/jira/<cloud id>`.
    pub api_url: String,
    /// The account of an API token. Empty sends the token as a bearer token.
    pub email: String,
    pub token: Option<TokenSource>,
    /// Replaces the network, for a test.
    pub transport: Option<Arc<dyn Transport>>,
    /// It is called after each request, for a person who looks for an error.
    pub trace: Option<Tracer>,
    /// Names for the custom fields of the site; see [`parse_fields`].
    pub fields: Fields,
    /// Refuses every request that is not a read, before it leaves this program.
    pub read_only: bool,
}

/// A site of Jira Cloud. It has every ability of docket except the one to change statuses.
pub struct Service {
    cfg: Config,
    api: http::Client,
    fields: BTreeMap<String, fields::Known>,
    me: Mutex<Option<Account>>,
}

fn refused(code: Code, tried: impl Into<String>, cause: impl Into<String>, next: impl Into<String>) -> Refusal {
    refuse(code, tried, cause, next).of(SERVICE)
}

/// A number without a zero before it.
fn is_number(s: &str) -> bool {
    !s.starts_with('0') && !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())
}

fn is_project(s: &str) -> bool {
    s.len() > 1 && s.starts_with(|c: char| c.is_ascii_uppercase()) && s.bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_')
}

fn project_of(key: &str) -> Option<&str> {
    let (project, number) = key.split_once('-')?;
    (is_project(project) && is_number(number)).then_some(project)
}

fn is_label(s: &str) -> bool {
    !s.is_empty() && !s.contains(['\t', '\n', '\x0c', '\r', ' '])
}

/// One request with what its refusals need.
#[derive(Default)]
struct Call {
    http: Request,
    /// The OAuth scope that the documentation gives for the call.
    scope: &'static str,
    /// A 404 is about this issue or project.
    about: String,
    /// The cause and the next step of a 404 that is not about one issue.
    gone: Option<(String, String)>,
    /// How to find out if a write is there. Empty means that the issue shows it.
    look: String,
}

impl Call {
    fn after(&self) -> &str {
        or(&self.look, "read the issue; write again only if the change is not there")
    }

    fn about(mut self, what: impl Into<String>) -> Call {
        self.about = what.into();
        self
    }

    fn gone(mut self, cause: impl Into<String>, next: impl Into<String>) -> Call {
        self.gone = Some((cause.into(), next.into()));
        self
    }
}

fn get(tried: impl Into<String>, path: impl Into<String>, query: Values) -> Call {
    Call { http: Request { tried: tried.into(), method: "GET", path: path.into(), query, ..Request::default() }, scope: "read:jira-work", ..Call::default() }
}

/// A read that needs a body.
fn ask(tried: impl Into<String>, path: &str, body: Json) -> Call {
    Call { http: Request { tried: tried.into(), method: "POST", path: path.into(), body: Body::Json(body), ..Request::default() }, scope: "read:jira-work", ..Call::default() }
}

/// A request that writes to an issue.
fn change(tried: impl Into<String>, method: &'static str, key: &str, rest: &str, body: Body) -> Call {
    Call { http: Request { tried: tried.into(), method, path: issue_path(key, rest), body, write: true, ..Request::default() }, scope: "write:jira-work", about: key.into(), ..Call::default() }
}

fn issue_path(key: &str, rest: &str) -> String {
    format!("/rest/api/2/issue/{}{rest}", escape_path(key))
}

const SEARCH_PATH: &str = "/rest/api/2/search/jql";
const PERMITTED_PATH: &str = "/rest/api/3/permissions/project";
const COUNT_PATH: &str = "/rest/api/3/search/approximate-count";

/// It looks at the method and not at the mark `write`, so a call that forgets the mark is a write here. The search, the question for
/// permissions and the count of issues are the only reads with another method than GET.
fn reads(method: &str, path: &str) -> bool {
    method == "GET" || method == "POST" && [SEARCH_PATH, PERMITTED_PATH, COUNT_PATH].contains(&path)
}

type Read<T> = std::result::Result<T, Mismatch>;

/// The key of an issue or a project. An entry without one is no answer.
fn key_of(v: &Json) -> Read<String> {
    match v.read_str("key")? {
        key if key.is_empty() => Err(Mismatch::lacks("key")),
        key => Ok(key),
    }
}

/// The entries of an answer that is a list.
fn entries(v: &Json) -> Read<&[Json]> {
    match v {
        Json::Array(all) => Ok(all),
        Json::Null => Err(Mismatch::lacks("list")),
        _ => Err(Mismatch("this is not a list".into())),
    }
}

// The permissions that the module uses, with the names of the Jira permission scheme.
const BROWSE: &str = "BROWSE_PROJECTS";
const EDIT_OWN: &str = "EDIT_OWN_COMMENTS";
const EDIT_ALL: &str = "EDIT_ALL_COMMENTS";
/// To change a project itself.
const ADMIN_PROJECT: &str = "ADMINISTER_PROJECTS";
const ADMIN_SITE: &str = "ADMINISTER";

/// The permission for each ability. All of them also need the one to browse, except the ones for the whole site.
const PERMISSIONS: [(&str, &str); 15] = [
    ("show", BROWSE),
    ("search", BROWSE),
    ("changelog", BROWSE),
    ("create", "CREATE_ISSUES"),
    ("comment", "ADD_COMMENTS"),
    ("edit-comment", EDIT_OWN),
    ("set", "EDIT_ISSUES"),
    ("assign", "ASSIGN_ISSUES"),
    ("move", "TRANSITION_ISSUES"),
    ("link", "LINK_ISSUES"),
    ("attach", "CREATE_ATTACHMENTS"),
    ("edit-project", ADMIN_PROJECT),
    ("create-project", ADMIN_SITE),
    ("delete-project", ADMIN_SITE),
    ("edit-fields", ADMIN_SITE),
];

impl Service {
    /// Makes no call.
    pub fn new(mut cfg: Config) -> Result<Service> {
        let trim = |s: &str| s.strip_suffix('/').unwrap_or(s).to_string();
        cfg.site = trim(&cfg.site);
        cfg.api_url = or(&trim(&cfg.api_url), &cfg.site).to_string();
        if cfg.token.is_none() {
            return Err(refused(Code::TokenMissing, "make a Jira client", "no token source was given", "set Config.token").into());
        }
        fields::check(&cfg.fields)?;
        let at = |address: &str| http::Config { service: SERVICE.into(), address: address.into(), ..http::Config::default() };
        // The address of the site goes only into links, so it is checked on its own.
        http::Client::new(at(&cfg.site))?;
        let sign = if cfg.email.is_empty() { Sign::Bearer } else { Sign::Basic(cfg.email.clone()) };
        let api = http::Client::new(http::Config { token: cfg.token.clone(), sign, trace: cfg.trace.clone(), transport: cfg.transport.clone(), ..at(&cfg.api_url) })?;
        Ok(Service { fields: fields::all(&cfg.fields), cfg, api, me: Mutex::new(None) })
    }

    /// Sends a request. It is the only place that does.
    fn send(&self, ctx: &Ctx, c: &Call) -> Result<http::Response> {
        if self.cfg.read_only && !reads(c.http.method, &c.http.path) {
            return Err(core::read_only(SERVICE, &c.http.tried));
        }
        let out = self.api.call(ctx, &c.http)?;
        match errors::explain(c, &out, self.cfg.api_url == self.cfg.site) {
            Some(r) => Err(r.into()),
            None => Ok(out),
        }
    }

    /// Sends a request whose answer does not matter.
    fn tell(&self, ctx: &Ctx, c: &Call) -> Result<()> {
        self.send(ctx, c).map(|_| ())
    }

    /// Sends a request and reads its answer.
    fn call<T>(&self, ctx: &Ctx, c: &Call, read: impl FnOnce(&Json) -> Read<T>) -> Result<T> {
        let out = self.send(ctx, c)?;
        out.json().and_then(|v| read(&v)).map_err(|e| self.unreadable(c, out.status, &e).into())
    }

    fn unreadable(&self, c: &Call, status: u16, e: &Mismatch) -> Refusal {
        let (code, next) = if c.http.write { (Code::OutcomeUnknown, c.after()) } else { (Code::ServiceUnavailable, "check the address of the site and any proxy, then try later") };
        Refusal { http_status: status, ..refused(code, &c.http.tried, e.cause("the answer is not an answer of the Jira REST API"), next) }
    }

    fn browse(&self, key: &str) -> String {
        format!("{}/browse/{key}", self.cfg.site)
    }

    fn me(&self) -> std::sync::MutexGuard<'_, Option<Account>> {
        self.me.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Asks which of these permissions the account has.
    fn permissions(&self, ctx: &Ctx, c: &Call, names: &[&'static str]) -> Result<Vec<&'static str>> {
        self.call(ctx, c, |v| {
            let all = v.read_object("permissions")?;
            let mut out = vec![];
            for n in names {
                if all.read_object(n)?.read_bool("havePermission")? {
                    out.push(*n);
                }
            }
            Ok(out)
        })
    }
}

impl core::Service for Service {
    fn info(&self) -> Info {
        Info {
            name: SERVICE,
            title: "Jira",
            key: (project_of, "DEMO-1"),
            project: (is_project, "DEMO"),
            label: (is_label, "needs-docs, without a space"),
            fields: self.fields.values().map(|f| f.field.clone()).collect(),
            query: r#"project = DEMO AND status = "To Do""#,
            settings: fields::version(&self.cfg.fields),
            lacks: vec![("edit-statuses", "the statuses of a Jira project come from its workflows, which docket does not change")],
        }
    }

    /// The site, or the gateway for a token with scopes.
    fn endpoint(&self) -> String {
        self.cfg.api_url.clone()
    }

    fn account(&self, ctx: &Ctx) -> Result<Account> {
        if let Some(me) = &*self.me() {
            return Ok(me.clone());
        }
        let c = Call { scope: "read:jira-user", ..get("find out whose token this is", "/rest/api/3/myself", Values::new()) };
        let (id, name, kind) = self.call(ctx, &c, |v| Ok((v.read_str("accountId")?, v.read_str("displayName")?, v.read_str("accountType")?)))?;
        if id.is_empty() {
            return Err(refused(Code::TokenRejected, c.http.tried, "Jira gave no account for this token, so it treats the calls as anonymous", errors::CHECK_TOKEN).into());
        }
        let kind = if kind.is_empty() || kind == "atlassian" { "user".into() } else { kind };
        let me = Account { id, name, kind, site: self.cfg.site.clone() };
        *self.me() = Some(me.clone());
        Ok(me)
    }

    /// Jira answers a write without a permission with the same 400 as a wrong input, so docket asks for the rights before each write.
    fn rights(&self, ctx: &Ctx, project: &str, key: &str) -> Result<Rights> {
        let mut names: Vec<&str> = PERMISSIONS.iter().map(|(_, n)| *n).chain([EDIT_ALL]).collect();
        names.sort_unstable();
        names.dedup();
        let mut query = values([("permissions", &names.join(","))]);
        let mut tried = "read the permissions of this account".to_string();
        if !key.is_empty() {
            query.insert("issueKey".into(), vec![key.into()]);
            tried += &format!(" for {key}");
        } else if !project.is_empty() {
            query.insert("projectKey".into(), vec![project.into()]);
            tried += &format!(" in the project {project}");
        }
        let c = get(tried, "/rest/api/3/mypermissions", query).about(or(key, project));
        let mut have = self.permissions(ctx, &c, &names)?;
        let granted = have.iter().map(|n| n.to_string()).collect();
        // The right to edit every comment includes the own ones.
        if have.contains(&EDIT_ALL) {
            have.push(EDIT_OWN);
        }
        let anywhere = key.is_empty() && project.is_empty();
        let ability = |(name, permission): &(&str, &str)| {
            let site = *permission == ADMIN_SITE;
            let mut wanted = vec![BROWSE, *permission];
            wanted.dedup();
            let missing: Vec<String> = wanted.into_iter().skip(usize::from(site)).filter(|n| !have.contains(n)).map(Into::into).collect();
            if !missing.is_empty() {
                Ability { missing, ..Ability::new(name, Can::No) }
            } else if anywhere && !site {
                Ability { note: "(in at least one project; name a project to be sure)".into(), ..Ability::new(name, Can::Partly) }
            } else {
                Ability::new(name, Can::Yes)
            }
        };
        let mut abilities: Vec<_> = PERMISSIONS.iter().map(ability).collect();
        let note = "(needs the global permission to browse users and groups; without it Jira gives an empty list)".into();
        abilities.push(Ability { note, ..Ability::new("find-person", Can::Unknown) });
        Ok(Rights { granted, abilities })
    }

    fn issue(&self, ctx: &Ctx, key: &str) -> Result<Issue> {
        self.read_issue(ctx, key)
    }

    fn projects(&self) -> Option<&dyn core::ProjectReader> {
        Some(self)
    }
    fn searcher(&self) -> Option<&dyn core::Searcher> {
        Some(self)
    }
    fn comments(&self) -> Option<&dyn core::CommentReader> {
        Some(self)
    }
    fn commenter(&self) -> Option<&dyn core::Commenter> {
        Some(self)
    }
    fn editor(&self) -> Option<&dyn core::Editor> {
        Some(self)
    }
    fn mover(&self) -> Option<&dyn core::Mover> {
        Some(self)
    }
    fn creator(&self) -> Option<&dyn core::Creator> {
        Some(self)
    }
    fn linker(&self) -> Option<&dyn core::Linker> {
        Some(self)
    }
    fn attacher(&self) -> Option<&dyn core::Attacher> {
        Some(self)
    }
    fn historian(&self) -> Option<&dyn core::Historian> {
        Some(self)
    }
    fn finder(&self) -> Option<&dyn core::Finder> {
        Some(self)
    }
    fn project_creator(&self) -> Option<&dyn core::ProjectCreator> {
        Some(self)
    }
    fn project_editor(&self) -> Option<&dyn core::ProjectEditor> {
        Some(self)
    }
    fn project_remover(&self) -> Option<&dyn core::ProjectRemover> {
        Some(self)
    }
    fn field_reader(&self) -> Option<&dyn core::FieldReader> {
        Some(self)
    }
    fn field_editor(&self) -> Option<&dyn core::FieldEditor> {
        Some(self)
    }
}
