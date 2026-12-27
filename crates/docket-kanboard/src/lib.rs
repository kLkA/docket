//! The module of docket for Kanboard. It calls the JSON-RPC API and turns every answer into a value of docket or into a refusal.

#[cfg(feature = "fake")]
pub mod fake;
mod manage;
mod pairs;
mod read;
mod rpc;
mod write;
mod zone;

pub use pairs::{load_pairs, parse_pairs, Pair, Pairs};

use docket_base::http::{self, Sign, Tracer, Transport};
use docket_base::json::{map, Mismatch, Value as Json};
use docket_base::text::or;
use docket_base::{Ability, Account, Can, Code, Ctx, Refusal, Result, TokenSource};
use docket_core::{
    Access, Attacher, CommentReader, Commenter, Creator, Editor, Fields, Finder, Info, Issue, Linker, Mover, ProjectCreator, ProjectEditor, ProjectReader, ProjectRemover, Rights, Searcher,
    StatusEditor, ABILITIES,
};
use rpc::call;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard};
use write::FIELDS;
use zone::Zone;

const SERVICE: &str = "kanboard";

/// Describes one server with one account. Address, user and token are required.
#[derive(Clone, Default)]
pub struct Config {
    /// The address of the web page, such as `https://board.example.com`.
    pub address: String,
    /// The user name. The API user "jsonrpc" of the whole application does not work, because it is no person: a comment would have no author.
    pub user: String,
    /// A personal API token of this user. The password works too, if the account has no second factor.
    pub token: Option<TokenSource>,
    /// Gives names to the free pairs of name and value of a task; see [`parse_pairs`].
    pub pairs: Pairs,
    /// Replaces the network.
    pub transport: Option<Arc<dyn Transport>>,
    /// It is called after each request, for a person who looks for an error.
    pub trace: Option<Tracer>,
    /// Refuses every request that is not a read, before it leaves this program.
    pub read_only: bool,
}

/// A server of Kanboard. Several threads can use it.
pub struct Service {
    address: String,
    pairs: Pairs,
    read_only: bool,
    api: http::Client,
    info: Info,
    known: Mutex<Known>,
}

/// What does not change during a command.
#[derive(Default)]
struct Known {
    me: Option<User>,
    zone: Option<Arc<Zone>>,
    /// The number of each project whose identifier was used.
    projects: BTreeMap<String, i64>,
}

/// A whole number above zero with at most 18 digits.
fn is_id(s: &str) -> bool {
    (1..=18).contains(&s.len()) && !s.starts_with('0') && s.bytes().all(|b| b.is_ascii_digit())
}

fn is_project(s: &str) -> bool {
    is_id(s) || s.len() <= 50 && s.starts_with(|c: char| c.is_ascii_uppercase()) && s.bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
}

fn is_label(s: &str) -> bool {
    let space = |c: char| matches!(c, ' ' | '\t' | '\n' | '\r' | '\x0c');
    !s.is_empty() && !s.starts_with(space) && !s.ends_with(space) && !s.contains('\n')
}

/// Project and number of a key. The number is the one of the task, and it counts through all projects.
fn split_key(key: &str) -> Option<(&str, i64)> {
    let (project, number) = key.split_once('-')?;
    (is_project(project) && is_id(number)).then(|| Some((project, number.parse().ok()?)))?
}

fn project_of_key(key: &str) -> Option<&str> {
    split_key(key).map(|(project, _)| project)
}

fn refuse(code: Code, tried: impl Into<String>, cause: impl Into<String>, next: impl Into<String>) -> Refusal {
    docket_base::refuse(code, tried, cause, next).of(SERVICE)
}

const APPLICATION: &str = "jsonrpc";

impl Service {
    /// Makes no call.
    pub fn new(cfg: Config) -> Result<Service> {
        let address = cfg.address.trim_end_matches('/');
        let address = address.strip_suffix("/jsonrpc.php").unwrap_or(address).to_string();
        let tried = "make a Kanboard client";
        if cfg.token.is_none() {
            return Err(refuse(Code::TokenMissing, tried, "no token source was given", "set Config.token").into());
        }
        if cfg.user.is_empty() || cfg.user.contains(':') {
            return Err(refuse(Code::InvalidInput, tried, "there is no user name, or it has a colon", "give your user name").into());
        }
        if cfg.user == APPLICATION {
            let cause = format!("the user {APPLICATION} is the whole application and no person, so a comment would have no author");
            return Err(refuse(Code::InvalidInput, tried, cause, "give your own user name, with a token from My profile, API").into());
        }
        pairs::check(&cfg.pairs)?;
        let api = http::Client::new(http::Config { service: SERVICE.into(), address: address.clone(), token: cfg.token, sign: Sign::Basic(cfg.user), trace: cfg.trace, transport: cfg.transport })?;
        let mut fields: Vec<_> = FIELDS.iter().map(|f| docket_core::Field { needed: f.name == "title", ..docket_core::Field::new(f.name, f.kind) }).collect();
        fields.extend(cfg.pairs.iter().filter_map(|(name, p)| Some(docket_core::Field::new(name, docket_core::Kind::named(&p.kind)?))));
        let info = Info {
            name: SERVICE,
            title: "Kanboard",
            key: (project_of_key, "GARDEN-1"),
            project: (is_project, "GARDEN"),
            label: (is_label, "needs docs"),
            fields,
            query: r#"status:open assignee:me column:"Work in progress""#,
            settings: pairs::version(&cfg.pairs),
            lacks: vec![
                ("changelog", "Kanboard does not give the old and the new values of a change"),
                ("edit-fields", "Kanboard has no custom fields, only free pairs of name and value; docket gives them a name with the option pairs"),
            ],
        };
        Ok(Service { address, pairs: cfg.pairs, read_only: cfg.read_only, api, info, known: Mutex::default() })
    }

    fn known(&self) -> MutexGuard<'_, Known> {
        self.known.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn user(&self, ctx: &Ctx) -> Result<User> {
        if let Some(me) = &self.known().me {
            return Ok(me.clone());
        }
        let tried = "find out whose token this is";
        let me = self.send(ctx, tried, vec![call("getMe", map([]))])?.read(User::read)?;
        if me.id == 0 {
            return Err(refuse(Code::TokenRejected, tried, "Kanboard gave no account for this token", rpc::CHECK_TOKEN).into());
        }
        self.known().me = Some(me.clone());
        Ok(me)
    }

    /// The time zone of the server. A date without a time belongs to it.
    fn zone(&self, ctx: &Ctx) -> Result<Arc<Zone>> {
        if let Some(zone) = &self.known().zone {
            return Ok(zone.clone());
        }
        let tried = "read the time zone of the server";
        let name = self.send(ctx, tried, vec![call("getTimezone", map([]))])?.read(rpc::text)?;
        self.set_zone(tried, &name)
    }

    fn set_zone(&self, tried: &str, name: &str) -> Result<Arc<Zone>> {
        let Some(zone) = Zone::load(name) else {
            let cause = format!("this computer does not know the time zone {name} of the server");
            return Err(refuse(Code::ServiceUnavailable, tried, cause, "install the time zone data of the system; most Linux systems have it in the package tzdata").into());
        };
        let zone = Arc::new(zone);
        self.known().zone = Some(zone.clone());
        Ok(zone)
    }
}

#[derive(Clone, Default)]
struct User {
    id: i64,
    username: String,
    name: String,
    role: String,
}

impl User {
    fn read(v: &Json) -> std::result::Result<User, Mismatch> {
        Ok(User { id: v.read_int("id")?, username: v.read_str("username")?, name: v.read_str("name")?, role: v.read_str("role")? })
    }

    fn title(&self) -> &str {
        or(&self.name, &self.username)
    }
}

// The roles in a project, and the one of an administrator of the server.
const VIEWER: &str = "project-viewer";
const MEMBER: &str = "project-member";
const MANAGER: &str = "project-manager";
const ADMIN: &str = "app-admin";

fn access(role: &str) -> Access {
    match role {
        VIEWER => Access::Read,
        MEMBER => Access::Write,
        MANAGER => Access::Admin,
        _ => Access::Unknown, // a role that the administrator made
    }
}

/// Says if an account can do something. `in_project` is false when no project was named.
fn ability(name: &str, me: &User, in_project: bool, role: &str) -> Ability {
    let mut a = Ability::new(name, Can::Yes);
    let least = if matches!(name, "edit-project" | "delete-project" | "edit-statuses") { MANAGER } else { MEMBER };
    if matches!(name, "show" | "search" | "find-person" | "changelog" | "edit-fields") {
        // Everybody who sees the project can do it.
    } else if name == "create-project" {
        if me.role != ADMIN && me.role != "app-manager" {
            (a.can, a.missing) = (Can::No, vec!["app-manager".into()]);
        }
    } else if !in_project {
        (a.can, a.note) = (Can::Partly, "(in projects where this account is a member; name a project to be sure)".into());
    } else if role.is_empty() || role == VIEWER || role == MEMBER && least == MANAGER {
        (a.can, a.missing) = (Can::No, vec![least.into()]);
    } else if access(role) == Access::Unknown {
        (a.can, a.note) = (Can::Unknown, format!("(the role {role} is one of this server)"));
    }
    if name == "link" && me.role != ADMIN && a.can != Can::No {
        // Without the list nobody can say which number a type of link has.
        (a.can, a.missing, a.note) = (Can::No, vec![ADMIN.into()], "(only an administrator may read the types of links)".into());
    }
    a
}

impl docket_core::Service for Service {
    fn info(&self) -> Info {
        self.info.clone()
    }

    fn account(&self, ctx: &Ctx) -> Result<Account> {
        let me = self.user(ctx)?;
        Ok(Account { id: me.id.to_string(), name: me.title().into(), kind: "user".into(), site: self.address.clone() })
    }

    fn rights(&self, ctx: &Ctx, project: &str, key: &str) -> Result<Rights> {
        let me = self.user(ctx)?;
        let mut tried = "read the role of this account".to_string();
        let mut id = 0;
        if !key.is_empty() {
            tried += &format!(" for {key}");
            id = self.task(ctx, &tried, key)?.project;
        } else if !project.is_empty() {
            tried += &format!(" in the project {project}");
            id = self.project_of(ctx, &tried, project)?.id;
        }
        let mut role = String::new();
        if id != 0 {
            let c = call("getProjectUserRole", map([("project_id", id.into()), ("user_id", me.id.into())])).about(format!("the project {project}"));
            role = self.send(ctx, &tried, vec![c])?.read(rpc::text)?;
        }
        let abilities = ABILITIES.iter().map(|n| ability(n, &me, id != 0, &role)).collect();
        let mut granted = vec![me.role];
        if !role.is_empty() {
            granted.push(role);
        }
        Ok(Rights { granted, abilities })
    }

    fn issue(&self, ctx: &Ctx, key: &str) -> Result<Issue> {
        self.read_issue(ctx, key)
    }

    fn endpoint(&self) -> String {
        self.address.clone()
    }

    fn check_values(&self, set: &Fields) -> Result<()> {
        self.check_set(set)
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
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn forms() {
        for (key, project) in [
            ("GARDEN-31", Some("GARDEN")),
            ("7-31", Some("7")),
            ("A1-1", Some("A1")),
            ("GARDEN-031", None),
            ("garden-1", None),
            ("07-1", None),
            ("GARDEN", None),
            ("GARDEN-1-2", None),
            ("-1", None),
            ("A-1234567890123456789", None),
            ("A-1\n", None),
        ] {
            assert_eq!(project_of_key(key), project, "{key}");
        }
        assert!(is_project(&"A".repeat(50)) && !is_project(&"A".repeat(51)) && !is_project("1A"));
        for (label, good) in [("needs docs", true), ("x", true), ("", false), (" x", false), ("x\t", false), ("a\nb", false)] {
            assert_eq!(is_label(label), good, "{label:?}");
        }
    }

    #[test]
    fn a_role_of_the_server_is_unknown() {
        let me = User { role: "app-user".into(), ..User::default() };
        assert_eq!(ability("comment", &me, true, "carpenter").note, "(the role carpenter is one of this server)");
        assert_eq!(ability("edit-project", &me, true, MEMBER).missing, [MANAGER]);
        assert_eq!(ability("comment", &me, false, "").can, Can::Partly);
        assert_eq!(ability("link", &me, true, MANAGER).missing, [ADMIN]);
    }
}
