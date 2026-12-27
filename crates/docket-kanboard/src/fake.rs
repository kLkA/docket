//! A fake of the parts of the API of Kanboard that this module calls. It holds an invented project, keeps changes in memory, and needs no
//! network. The answers follow a server of version 1.2.60.
//!
//! The user chooses the account: [`user`] gives its name, and every account has the same [`token`].

use crate::zone::Zone;
use crate::{Config, ADMIN, MANAGER, MEMBER, VIEWER};
use docket_base::hash::from_base64;
use docket_base::http::{Fake, Handler, Response, Wire};
use docket_base::json::{map, Value};
use docket_base::text::or;
use docket_base::{static_token, Time};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard};

/// The accounts of the fake, the one with every right first.
///
/// - kanboard-reader may only read
/// - kanboard-guest is in no project
/// - kanboard-member may write and is no administrator
/// - kanboard-expired gets 401
pub const ACCOUNTS: [&str; 5] = ["kanboard", "kanboard-reader", "kanboard-guest", "kanboard-member", "kanboard-expired"];

/// The address of the fake.
pub const ADDRESS: &str = "https://board.example";

const TOKEN: &str = "demo-token-kanboard";

/// The token of an account.
pub fn token(_account: &str) -> &'static str {
    TOKEN
}

/// The user name of an account.
pub fn user(account: &str) -> &'static str {
    match account {
        "kanboard" => "ana",
        "kanboard-reader" => "ria",
        "kanboard-guest" => "gus",
        "kanboard-member" => "ben",
        _ => "nobody",
    }
}

struct Human {
    id: i64,
    username: &'static str,
    name: &'static str,
    app: &'static str,
    role: &'static str,
}

const PEOPLE: [Human; 5] = [
    Human { id: 1, username: "ana", name: "Ana Demo", app: ADMIN, role: MANAGER },
    Human { id: 2, username: "ben", name: "Ben Demo", app: "app-user", role: MEMBER },
    Human { id: 3, username: "benita", name: "", app: "app-user", role: MEMBER },
    Human { id: 4, username: "ria", name: "Ria Demo", app: "app-user", role: VIEWER },
    Human { id: 5, username: "gus", name: "Gus Demo", app: "app-user", role: "" },
];

/// Number, number of the opposite, and text.
const LINKS: [(i64, i64, &str); 3] = [(1, 1, "relates to"), (2, 3, "blocks"), (3, 2, "is blocked by")];

/// The number of the project GARDEN.
const GARDEN: i64 = 7;

struct Task {
    values: Value,
    tags: Vec<String>,
    comments: Vec<Value>,
    files: BTreeMap<String, Vec<u8>>,
    pairs: BTreeMap<String, String>,
}

/// A project that a client made.
struct Made {
    values: Value,
    columns: Vec<Value>,
}

struct State {
    tasks: BTreeMap<i64, Task>,
    columns: Vec<Value>,
    made: BTreeMap<i64, Made>,
    /// Task, type and other task.
    links: Vec<(i64, i64, i64)>,
    writes: usize,
    next: i64,
    drop: bool,
    fail: bool,
}

/// The fake. A clone is the same server.
#[derive(Clone)]
pub struct Server(Arc<Mutex<State>>);

fn column(id: i64, title: &str) -> Value {
    map([("id", id.into()), ("title", title.into())])
}

fn comment(id: i64, of: i64, by: &Human, text: &str) -> Value {
    map([
        ("id", id.into()),
        ("task_id", of.into()),
        ("user_id", by.id.into()),
        ("date_creation", 1893578400.into()),
        ("comment", text.into()),
        ("visibility", "app-user".into()),
        ("username", by.username.into()),
        ("name", by.name.into()),
    ])
}

fn number(v: &Value) -> i64 {
    v.number().unwrap_or(0.0) as i64
}

/// The number of a task in its key.
fn of_key(key: &str) -> i64 {
    key.rsplit('-').next().and_then(|n| n.parse().ok()).unwrap_or(0)
}

impl Default for Server {
    fn default() -> Server {
        Server::new()
    }
}

impl Server {
    /// A fake with the invented project GARDEN.
    pub fn new() -> Server {
        let mut a = Task::new(31, "The hose leaks", 21);
        a.values.set("description", "Water runs out at the tap.".into());
        for (k, v) in [("owner_id", 1), ("creator_id", 2), ("priority", 2)] {
            a.values.set(k, v.into());
        }
        a.tags = vec!["needs docs".into()];
        a.comments = vec![comment(41, 31, &PEOPLE[1], "I saw it too."), comment(42, 31, &PEOPLE[0], "A new ring is on the way.")];
        Server(Arc::new(Mutex::new(State {
            tasks: BTreeMap::from([(31, a), (32, Task::new(32, "Plant the beans", 20))]),
            columns: vec![column(20, "To Do"), column(21, "In Progress"), column(22, "In Review"), column(23, "Done")],
            made: BTreeMap::new(),
            links: vec![],
            writes: 0,
            next: 900,
            drop: false,
            fail: false,
        })))
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The settings of a service that talks to this fake with an account.
    pub fn config(&self, account: &str) -> Config {
        Config { address: ADDRESS.into(), user: user(account).into(), token: Some(static_token(token(account))), transport: Some(Arc::new(Fake(Arc::new(self.clone())))), ..Config::default() }
    }

    /// The number of changes.
    pub fn writes(&self) -> usize {
        self.state().writes
    }

    /// Makes the fake take every write and do nothing.
    pub fn drop_writes(&self) {
        self.state().drop = true;
    }

    /// Makes the fake answer every write with false.
    pub fn fail_writes(&self) {
        self.state().fail = true;
    }

    /// Changes title or status of a task, as another person would do. A new status is a new column.
    pub fn change(&self, key: &str, field: &str, value: &str) {
        let mut s = self.state();
        let id = s.next + 1;
        if field == "status" {
            s.next = id;
            s.columns.push(column(id, value));
        }
        if let Some(t) = s.tasks.get_mut(&of_key(key)) {
            match field {
                "status" => t.values.set("column_id", id.into()),
                _ => t.values.set(field, value.into()),
            }
        }
    }

    /// The content of the files of a task by name.
    pub fn files(&self, key: &str) -> BTreeMap<String, Vec<u8>> {
        self.state().tasks.get(&of_key(key)).map(|t| t.files.clone()).unwrap_or_default()
    }

    /// The free pairs of a task.
    pub fn pairs(&self, key: &str) -> BTreeMap<String, String> {
        self.state().tasks.get(&of_key(key)).map(|t| t.pairs.clone()).unwrap_or_default()
    }
}

/// An answer without a result.
fn error(code: i64, message: &str, id: &Value) -> Value {
    map([("jsonrpc", "2.0".into()), ("error", map([("code", code.into()), ("message", message.into())])), ("id", id.clone())])
}

impl Handler for Server {
    fn handle(&self, r: &Wire) -> Response {
        if r.plain_path() != "/jsonrpc.php" {
            return Response::of(404, &map([]));
        }
        let (name, token) = r.basic().unwrap_or_default();
        let Some(me) = PEOPLE.iter().find(|p| p.username == name && token == TOKEN) else {
            return Response::of(401, &error(401, "Unauthorized", &Value::Null));
        };
        let mut s = self.state();
        match r.json() {
            Value::Array(all) => Response::of(200, &all.iter().map(|c| s.one(me, c).1).collect()),
            c @ Value::Object(_) => {
                let (status, body) = s.one(me, &c);
                Response::of(status, &body)
            }
            _ => Response::of(200, &error(-32700, "Parse error", &Value::Null)),
        }
    }
}

fn garden() -> Value {
    map([
        ("id", GARDEN.into()),
        ("name", "Garden".into()),
        ("identifier", "GARDEN".into()),
        ("description", "Everything for the garden.".into()),
        ("is_active", 1.into()),
        ("owner_id", 1.into()),
        ("priority_start", 0.into()),
        ("priority_end", 3.into()),
    ])
}

/// A result, or the code of an error.
type Outcome = std::result::Result<Value, i64>;

impl State {
    /// Answers a call. A single call without the right gives the status 403.
    fn one(&mut self, me: &Human, c: &Value) -> (u16, Value) {
        match self.result(me, c.get("method").text(), c.get("params")) {
            Ok(result) => (200, map([("jsonrpc", "2.0".into()), ("result", result), ("id", c.get("id").clone())])),
            Err(403) => (403, error(403, "Forbidden", c.get("id"))),
            Err(code) => (200, error(code, "Method not found", c.get("id"))),
        }
    }

    fn fresh(&mut self) -> i64 {
        self.next += 1;
        self.next
    }

    fn result(&mut self, me: &Human, method: &str, p: &Value) -> Outcome {
        // What needs no project.
        match method {
            "getMe" => return Ok(map([("id", me.id.into()), ("username", me.username.into()), ("name", me.name.into()), ("role", me.app.into())])),
            "getTimezone" => return Ok("Europe/Berlin".into()),
            "getMyProjects" => return Ok(Value::Array(if me.role.is_empty() { vec![] } else { vec![garden()] })),
            "getProjectByIdentifier" => {
                let key = p.get("identifier");
                if let Some(o) = self.made.values().find(|o| o.values.get("identifier") == key && me.id == 1) {
                    return Ok(o.values.clone());
                }
                return Ok(if key.text() == "GARDEN" && !me.role.is_empty() { garden() } else { false.into() });
            }
            "createProject" => return self.create_project(me, p),
            "updateColumn" => {
                self.writes += 1;
                for c in self.made.values_mut().flat_map(|o| &mut o.columns).filter(|c| c.get("id").int() == Some(number(p.get("column_id")))) {
                    c.set("title", p.get("title").clone());
                }
                return Ok(true.into());
            }
            "getAllLinks" if me.app != ADMIN => return Err(403),
            "getAllLinks" => return Ok(LINKS.iter().map(|(id, opposite, label)| map([("id", (*id).into()), ("label", (*label).into()), ("opposite_id", (*opposite).into())])).collect()),
            "getComment" | "updateComment" => {
                let id = number(p.get("comment_id")) + number(p.get("id"));
                let found = self.tasks.values_mut().flat_map(|t| &mut t.comments).find(|c| c.get("id").int() == Some(id) && !me.role.is_empty());
                let Some(c) = found else { return Err(403) };
                if method == "getComment" {
                    return Ok(c.clone());
                }
                self.writes += 1;
                if !self.drop {
                    c.set("comment", p.get("content").clone());
                }
                return Ok(true.into());
            }
            _ => {}
        }
        let project = number(p.get("project_id"));
        if me.id == 1 && self.made.contains_key(&project) {
            return Ok(self.made_part(method, project, p));
        }
        let task = number(p.get(if method == "updateTask" { "id" } else { "task_id" }));
        let allowed = if p.get("project_id").is_null() { self.tasks.contains_key(&task) } else { project == GARDEN };
        if me.role.is_empty() || !allowed {
            return Err(403);
        }
        if method.starts_with("get") || method.starts_with("search") {
            return self.read(method, p, task);
        }
        if me.role == VIEWER {
            return Err(403);
        }
        self.writes += 1;
        if self.fail {
            return Ok(false.into());
        }
        if self.drop {
            return Ok(match method {
                "createTask" => 31.into(),
                "createComment" | "createTaskFile" | "createTaskLink" => 999.into(),
                _ => true.into(),
            });
        }
        self.write(me, method, p, task)
    }

    fn create_project(&mut self, me: &Human, p: &Value) -> Outcome {
        if me.app != ADMIN {
            return Err(403);
        }
        self.writes += 1;
        let id = self.fresh();
        if !self.drop {
            let values = map([
                ("id", id.into()),
                ("identifier", p.get("identifier").clone()),
                ("name", p.get("name").clone()),
                ("description", p.get("description").clone()),
                ("is_active", 1.into()),
                ("owner_id", me.id.into()),
                ("priority_end", 3.into()),
            ]);
            self.made.insert(id, Made { values, columns: vec![column(id * 10 + 1, "Backlog"), column(id * 10 + 2, "Done")] });
        }
        Ok(id.into())
    }

    fn read(&self, method: &str, p: &Value, task: i64) -> Outcome {
        let t = self.tasks.get(&task);
        Ok(match method {
            "getProjectById" => garden(),
            "getProjectUserRole" => PEOPLE.iter().find(|x| x.id == number(p.get("user_id"))).map_or("", |x| x.role).into(),
            "getColumns" => self.columns.clone().into(),
            "getAllTasks" => self.tasks.values().map(|_| map([])).collect(),
            "getAllCategories" => vec![map([("id", 61.into()), ("name", "Water".into())]), map([("id", 62.into()), ("name", "Seeds".into())])].into(),
            "getProjectUsers" | "getAssignableUsers" => {
                let seen = PEOPLE.iter().filter(|x| !x.role.is_empty() && (method == "getProjectUsers" || x.role != VIEWER));
                (&seen.map(|x| (x.id.to_string(), or(x.name, x.username).to_string())).collect::<BTreeMap<_, _>>()).into()
            }
            "searchTasks" if p.get("query").text() != "status:open" => vec![].into(),
            "searchTasks" => self.tasks.values().filter(|t| t.values.get("is_active").int() == Some(1)).map(|t| t.values.clone()).collect(),
            "getTask" => t.map(|t| t.values.clone()).unwrap_or_default(),
            "getTaskTags" => (&t.map(|t| t.tags.iter().enumerate().map(|(i, l)| ((i + 1).to_string(), l.clone())).collect::<BTreeMap<_, _>>()).unwrap_or_default()).into(),
            "getTaskMetadata" => (&t.map(|t| t.pairs.clone()).unwrap_or_default()).into(),
            "getAllComments" => t.map(|t| t.comments.clone()).unwrap_or_default().into(),
            "getAllTaskLinks" => self.links.iter().filter_map(|l| self.link_of(task, l)).collect(),
            _ => return Err(-32601),
        })
    }

    /// A link as one of its two tasks sees it.
    fn link_of(&self, task: i64, &(from, kind, to): &(i64, i64, i64)) -> Option<Value> {
        let label = |id: i64| LINKS.iter().find(|l| l.0 == id);
        let kind = label(kind)?;
        let (other, label) = if to == task {
            (from, label(kind.1)?.2)
        } else if from == task {
            (to, kind.2)
        } else {
            return None;
        };
        let o = &self.tasks.get(&other)?.values;
        let column = self.columns.iter().find(|c| c.get("id") == o.get("column_id")).map_or("", |c| c.get("title").text());
        Some(map([
            ("id", 1.into()),
            ("task_id", other.into()),
            ("label", label.into()),
            ("title", o.get("title").clone()),
            ("is_active", o.get("is_active").clone()),
            ("project_id", GARDEN.into()),
            ("column_title", column.into()),
        ]))
    }

    fn write(&mut self, me: &Human, method: &str, p: &Value, task: i64) -> Outcome {
        if method == "createTask" {
            let id = self.fresh();
            let mut t = Task::new(id, "", 20);
            t.set(p);
            self.tasks.insert(id, t);
            return Ok(id.into());
        }
        if method == "createTaskLink" {
            let l = (task, number(p.get("link_id")), number(p.get("opposite_task_id")));
            if self.links.contains(&l) {
                return Ok(false.into());
            }
            self.links.push(l);
            return Ok(self.links.len().into());
        }
        let id = self.next + 1;
        let to = p.get("column_id");
        let column = self.columns.iter().any(|c| c.get("id") == to);
        let Some(t) = self.tasks.get_mut(&task) else { return Err(403) };
        match method {
            "updateTask" => t.set(p),
            "saveTaskMetadata" => t.pairs.extend(p.get("values").members().iter().map(|(k, v)| (k.clone(), v.text().to_string()))),
            "closeTask" => t.values.set("is_active", 0.into()),
            "openTask" => t.values.set("is_active", 1.into()),
            "moveTaskPosition" if !column => return Ok(false.into()),
            "moveTaskPosition" => t.values.set("column_id", to.clone()),
            "createComment" if number(p.get("user_id")) != me.id => return Ok(false.into()),
            "createComment" => {
                t.comments.push(comment(id, task, me, p.get("content").text()));
                return Ok(self.fresh().into());
            }
            "createTaskFile" => {
                let Some(raw) = from_base64(p.get("blob").text()) else { return Ok(false.into()) };
                t.files.insert(p.get("filename").text().into(), raw);
                return Ok(self.fresh().into());
            }
            _ => return Err(-32601),
        }
        Ok(true.into())
    }

    /// Answers for a project that a client made.
    fn made_part(&mut self, method: &str, id: i64, p: &Value) -> Value {
        if !method.starts_with("get") {
            self.writes += 1;
        }
        if method == "removeProject" {
            self.made.remove(&id);
            return true.into();
        }
        let next = self.next + 1;
        let Some(o) = self.made.get_mut(&id) else { return false.into() };
        match method {
            "getProjectById" => return o.values.clone(),
            "getProjectUserRole" => return MANAGER.into(),
            "getProjectUsers" => return map([("1", "Ana Demo".into())]),
            "getColumns" => return o.columns.clone().into(),
            "getAllTasks" => return vec![].into(),
            "updateProject" => {
                for k in ["name", "description"] {
                    if !p.get(k).is_null() {
                        o.values.set(k, p.get(k).clone());
                    }
                }
            }
            "addColumn" => {
                self.next = next;
                o.columns.push(column(next, p.get("title").text()));
            }
            _ => {}
        }
        true.into()
    }
}

impl Task {
    fn new(id: i64, title: &str, column: i64) -> Task {
        let mut values = map([("title", title.into()), ("description", "".into()), ("reference", "".into())]);
        for (k, v) in [
            ("id", id),
            ("project_id", GARDEN),
            ("column_id", column),
            ("swimlane_id", 1),
            ("category_id", 0),
            ("owner_id", 0),
            ("creator_id", 1),
            ("is_active", 1),
            ("priority", 0),
            ("score", 0),
            ("date_due", 0),
            ("date_started", 0),
            ("date_creation", 1893484800),
            ("date_modification", 1893578400),
        ] {
            values.set(k, v.into());
        }
        Task { values, tags: vec![], comments: vec![], files: BTreeMap::new(), pairs: BTreeMap::new() }
    }

    fn set(&mut self, p: &Value) {
        for (k, v) in p.members() {
            match k.as_str() {
                "id" | "project_id" => {}
                "tags" => self.tags = v.list().iter().map(|l| l.text().to_string()).collect(),
                "date_due" | "date_started" => self.values.set(k, seconds(v.text()).into()),
                "owner_id" | "category_id" | "priority" | "score" => self.values.set(k, number(v).into()),
                _ => self.values.set(k, v.clone()),
            }
        }
    }
}

/// Reads a time such as `2030-07-31 00:00` in the time zone of the fake. Another text is no date.
fn seconds(text: &str) -> i64 {
    let zone = Zone::load("Europe/Berlin").expect("the time zone data of the system");
    Time::parse(&format!("{}:00Z", text.replacen(' ', "T", 1))).map_or(0, |t| zone.seconds_of(t))
}
