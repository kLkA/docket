//! A fake of the parts of the API of Vikunja that this module calls. It holds an invented project, keeps changes in memory, and needs no
//! network. The answers follow a server of version 2.9.1.
//!
//! The token chooses the account: [`token`] turns the name of an account into its token.

use crate::Config;
use docket_base::http::{Fake, Handler, Response, Wire};
use docket_base::json::{map, Value};
use docket_base::static_token;
use docket_base::text::lower;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex, MutexGuard};

/// The accounts of the fake, the one with every right first.
///
/// - `vikunja-reader` may only read
/// - `vikunja-guest` sees no project
/// - `vikunja-expired` gets 401
/// - `vikunja-scoped` has a token that may only read
pub const ACCOUNTS: [&str; 5] = ["vikunja", "vikunja-reader", "vikunja-guest", "vikunja-expired", "vikunja-scoped"];

/// The address of the fake.
pub const ADDRESS: &str = "https://tasks.example";

const TOKEN_START: &str = "tk_demo_";

/// The token of an account.
pub fn token(account: &str) -> String {
    format!("{TOKEN_START}{account}")
}

/// The fake. A clone is the same server.
#[derive(Clone)]
pub struct Server(Arc<Mutex<State>>);

/// The number of the project GARDEN.
const GARDEN: i64 = 7;
const BOARD: i64 = 40;
const DONE_BUCKET: i64 = 53;
const NEVER: &str = "0001-01-01T00:00:00Z";

struct Task {
    id: i64,
    index: i64,
    values: BTreeMap<String, Value>,
    assignees: Vec<i64>,
    labels: Vec<i64>,
    bucket: i64,
    done: bool,
    comments: Vec<Value>,
    files: BTreeMap<String, Vec<u8>>,
    updated: i64,
    author: i64,
}

#[derive(PartialEq)]
struct Link {
    from: i64,
    to: i64,
    kind: String,
}

struct State {
    tasks: Vec<Task>,
    links: Vec<Link>,
    /// The number of a label is the index and one.
    labels: Vec<String>,
    buckets: Vec<Value>,
    /// The projects that a client made.
    made: BTreeMap<String, Value>,
    writes: usize,
    /// The old index of a task and the new one.
    moved: BTreeMap<i64, i64>,
    drop: bool,
    refuse_files: bool,
    no_board: bool,
    per_page: usize,
    next: i64,
}

fn person(id: i64) -> Value {
    let (username, name) = [("ana", "Ana Demo"), ("ben", "Ben Demo"), ("benita", "")][id as usize - 1];
    map([("id", id.into()), ("username", username.into()), ("name", name.into())])
}

fn people() -> Vec<Value> {
    (1..=3).map(person).collect()
}

fn column(id: i64, title: &str, position: i64) -> Value {
    map([("id", id.into()), ("title", title.into()), ("position", position.into()), ("limit", 0.into())])
}

fn note(id: i64, author: i64, text: &str, created: &str) -> Value {
    map([("id", id.into()), ("author", person(author)), ("comment", text.into()), ("created", created.into())])
}

fn opposite(kind: &str) -> &str {
    let pairs = [("subtask", "parenttask"), ("related", "related"), ("duplicateof", "duplicates"), ("blocking", "blocked"), ("precedes", "follows"), ("copiedfrom", "copiedto")];
    pairs.into_iter().find_map(|(a, b)| if a == kind { Some(b) } else { (b == kind).then_some(a) }).unwrap_or("")
}

const READ_SCOPES: [(&str, &[&str]); 5] = [
    ("projects", &["read_all", "read_one", "tasks_by_index", "users_search", "views_buckets"]),
    ("tasks", &["read_all"]),
    ("tasks_comments", &["read_all", "read_one"]),
    ("labels", &["read_all"]),
    ("other", &["user", "users"]),
];

const WRITE_SCOPES: [(&str, &[&str]); 6] = [
    ("projects", &["views_buckets_tasks_update", "views_buckets_create", "views_buckets_update", "create", "update", "delete", "count"]),
    ("tasks", &["create", "update_bulk"]),
    ("tasks_comments", &["create", "update"]),
    ("tasks_relations", &["create"]),
    ("tasks_attachments", &["create"]),
    ("labels", &["create"]),
];

fn scopes(all: bool) -> Value {
    let mut out: BTreeMap<&str, Vec<&str>> = READ_SCOPES.into_iter().map(|(k, v)| (k, v.to_vec())).collect();
    for (group, names) in WRITE_SCOPES.into_iter().filter(|_| all) {
        out.entry(group).or_default().extend(names);
    }
    Value::Object(out.into_iter().map(|(k, v)| (k.to_string(), v.into_iter().map(Value::from).collect())).collect())
}

fn number(v: &Value) -> i64 {
    v.number().unwrap_or(0.0) as i64
}

/// The numbers of a list of numbers, or of a list of objects with an id.
fn numbers(v: &Value) -> Vec<i64> {
    v.list().iter().map(|x| number(if x.is_object() { x.get("id") } else { x })).collect()
}

fn copy(into: &mut Value, from: &Value) {
    for (k, v) in from.members() {
        into.set(k, v.clone());
    }
}

fn fail(status: u16, code: i64, detail: &str) -> Response {
    Response::of(status, &map([("status", i64::from(status).into()), ("detail", detail.into()), ("code", code.into())]))
}

fn ok(v: &Value) -> Response {
    Response::of(200, v)
}

fn no_such_page() -> Response {
    fail(404, 0, "Not Found")
}

fn no_such_task() -> Response {
    fail(404, 4002, "This task does not exist")
}

fn hidden() -> Response {
    fail(403, 0, "You don't have the permission to see this")
}

fn bad_token() -> Response {
    Response::of(401, &map([("code", 11.into()), ("message", "missing, malformed, expired or otherwise invalid token provided".into())]))
}

impl Task {
    fn new(id: i64, index: i64, author: i64, bucket: i64) -> Task {
        Task { id, index, author, bucket, values: BTreeMap::new(), assignees: vec![], labels: vec![], done: false, comments: vec![], files: BTreeMap::new(), updated: 0 }
    }

    fn set(&mut self, values: &Value, names: &[&str]) {
        for name in names {
            match (*name, values.get(name)) {
                ("assignees", v) => self.assignees = numbers(v),
                ("done", v) => self.done = v.bool().unwrap_or(false),
                (_, Value::Null) => {
                    self.values.insert(name.to_string(), NEVER.into());
                }
                (_, v) => {
                    self.values.insert(name.to_string(), v.clone());
                }
            }
        }
        self.updated += 1;
    }
}

impl Default for Server {
    fn default() -> Server {
        Server::new()
    }
}

impl Server {
    /// A fake with the invented project GARDEN.
    pub fn new() -> Server {
        let mut hose = Task::new(101, 1, 2, 51);
        hose.values = [("title", Value::from("The hose leaks")), ("priority", 4.into()), ("description", "Water runs out at the tap.".into())].map(|(k, v)| (k.to_string(), v)).into();
        (hose.assignees, hose.labels) = (vec![1], vec![1]);
        hose.comments = vec![note(1, 2, "I saw it too.", "2030-01-02T09:00:00Z"), note(2, 1, "A new ring is on the way.", "2030-01-02T09:30:00Z")];
        let mut beans = Task::new(102, 2, 1, 50);
        beans.values.insert("title".into(), "Plant the beans".into());
        Server(Arc::new(Mutex::new(State {
            tasks: vec![hose, beans],
            links: vec![],
            labels: vec!["needs docs".into()],
            buckets: vec![column(50, "To Do", 100), column(51, "In Progress", 200), column(52, "In Review", 300), column(DONE_BUCKET, "Done", 400)],
            made: BTreeMap::new(),
            writes: 0,
            moved: BTreeMap::new(),
            drop: false,
            refuse_files: false,
            no_board: false,
            per_page: 50,
            next: 900,
        })))
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The settings of a service that talks to this fake with an account.
    pub fn config(&self, account: &str) -> Config {
        Config { address: ADDRESS.into(), token: Some(static_token(&token(account))), transport: Some(Arc::new(Fake(Arc::new(self.clone())))), ..Config::default() }
    }

    /// The number of changes.
    pub fn writes(&self) -> usize {
        self.state().writes
    }

    /// Takes every write from now on and does nothing.
    pub fn drop_writes(&self) {
        self.state().drop = true;
    }

    /// Answers an upload with 201 and an error, as the server does for a file that is too large.
    pub fn refuse_files(&self) {
        self.state().refuse_files = true;
    }

    /// Hides the board of the project.
    pub fn hide_board(&self) {
        self.state().no_board = true;
    }

    /// Sets the largest number of entries in one answer, as an admin does.
    pub fn set_page(&self, entries: usize) {
        self.state().per_page = entries.max(1);
    }

    /// Changes title or status of a task, as another person would do. A new status is a new column.
    pub fn change(&self, key: &str, field: &str, value: &str) {
        let mut s = self.state();
        let (id, position) = (s.next + 1, 0);
        let Some(t) = s.by_key(key) else { return };
        if field != "status" {
            t.values.insert(field.into(), value.into());
            return;
        }
        (t.bucket, t.done) = (id, false);
        s.next = id;
        s.buckets.push(column(id, value, position));
    }

    /// Gives a task a new number, as a move to another project and back does. The old one still finds it.
    pub fn renumber(&self, index: i64, to: i64) {
        let mut s = self.state();
        if let Some(t) = s.by_index(index) {
            t.index = to;
            s.moved.insert(index, to);
        }
    }

    /// The content of the files of a task by name.
    pub fn files(&self, key: &str) -> BTreeMap<String, Vec<u8>> {
        self.state().by_key(key).map(|t| t.files.clone()).unwrap_or_default()
    }
}

impl Handler for Server {
    fn handle(&self, r: &Wire) -> Response {
        self.state().answer(r)
    }
}

impl State {
    fn by_index(&mut self, index: i64) -> Option<&mut Task> {
        self.tasks.iter_mut().find(|t| t.index == index)
    }

    fn by_key(&mut self, key: &str) -> Option<&mut Task> {
        self.by_index(key.rsplit('-').next()?.parse().ok()?)
    }

    fn by_id(&mut self, id: i64) -> Option<&mut Task> {
        self.tasks.iter_mut().find(|t| t.id == id)
    }

    fn new_id(&mut self) -> i64 {
        self.next += 1;
        self.next
    }

    fn label(&self, id: i64) -> Value {
        map([("id", id.into()), ("title", (&self.labels[id as usize - 1]).into()), ("created_by", person(1))])
    }

    /// Shows a task. A linked task has no identifier and no links, as on the server.
    fn view(&self, t: &Task, linked: bool) -> Value {
        let mut o = map([
            ("id", t.id.into()),
            ("index", t.index.into()),
            ("project_id", GARDEN.into()),
            ("identifier", if linked { String::new() } else { format!("GARDEN-{}", t.index) }.into()),
            ("done", t.done.into()),
            ("done_at", NEVER.into()),
            ("description", "".into()),
            ("priority", 0.into()),
            ("percent_done", 0.into()),
            ("due_date", NEVER.into()),
            ("start_date", NEVER.into()),
            ("end_date", NEVER.into()),
            ("created", "2030-01-01T08:00:00Z".into()),
            ("updated", format!("2030-01-02T10:{:02}:00Z", t.updated).into()),
            ("assignees", Value::Null),
            ("labels", Value::Null),
            ("related_tasks", Value::Null),
            ("created_by", Value::Null),
            ("buckets", Value::Null),
        ]);
        for (k, v) in &t.values {
            o.set(k, v.clone());
        }
        if linked {
            return o;
        }
        o.set("created_by", person(t.author));
        if let Some(b) = self.buckets.iter().find(|b| !self.no_board && number(b.get("id")) == t.bucket) {
            o.set("buckets", vec![map([("id", t.bucket.into()), ("title", b.get("title").clone()), ("project_view_id", BOARD.into())])].into_iter().collect());
        }
        o.set("assignees", t.assignees.iter().map(|a| person(*a)).collect());
        o.set("labels", t.labels.iter().map(|l| self.label(*l)).collect());
        let mut related: BTreeMap<String, Vec<Value>> = BTreeMap::new();
        for l in &self.links {
            let (kind, other) = match t.id {
                id if id == l.from => (l.kind.as_str(), l.to),
                id if id == l.to => (opposite(&l.kind), l.from),
                _ => continue,
            };
            related.entry(kind.into()).or_default().extend(self.tasks.iter().filter(|t| t.id == other).map(|t| self.view(t, true)));
        }
        o.set("related_tasks", Value::Object(related.into_iter().map(|(k, v)| (k, v.into_iter().collect())).collect()));
        o
    }

    fn project(&self, permission: i64) -> Value {
        let view = |id: i64, title: &str, kind: &str, mode: &str, done: i64, position: i64| {
            map([("id", id.into()), ("title", title.into()), ("view_kind", kind.into()), ("bucket_configuration_mode", mode.into()), ("done_bucket_id", done.into()), ("position", position.into())])
        };
        let mut views = vec![view(39, "List", "list", "none", 0, 100)];
        if !self.no_board {
            views.push(view(BOARD, "Kanban", "kanban", "manual", DONE_BUCKET, 400));
        }
        map([
            ("id", GARDEN.into()),
            ("title", "Garden".into()),
            ("identifier", "GARDEN".into()),
            ("description", "Everything for the garden.".into()),
            ("owner", person(1)),
            ("is_archived", false.into()),
            ("is_shared", true.into()),
            ("parent_project_id", 0.into()),
            ("max_permission", permission.into()),
            ("views", views.into_iter().collect()),
        ])
    }

    /// One page of a list.
    fn page(&self, r: &Wire, items: Vec<Value>) -> Response {
        let size = r.param("per_page").parse().ok().filter(|n| (1..=self.per_page).contains(n)).unwrap_or(self.per_page);
        let page = r.param("page").parse().unwrap_or(1).max(1);
        let total = items.len();
        let part = items.into_iter().skip((page - 1) * size).take(size).collect();
        ok(&map([("items", part), ("total", total.into()), ("page", page.into()), ("per_page", size.into()), ("total_pages", total.div_ceil(size).into())]))
    }

    fn answer(&mut self, r: &Wire) -> Response {
        let whole = r.plain_path();
        let Some(path) = whole.strip_prefix("/api/v2/") else {
            return Response::of(404, &map([("message", "Not Found".into())]));
        };
        if path == "info" {
            return ok(&map([("version", "v2.9.1".into()), ("max_file_size", "20MB".into()), ("task_attachments_enabled", true.into())]));
        }
        let account = r.bearer().strip_prefix(TOKEN_START).filter(|a| ACCOUNTS.contains(a) && *a != "vikunja-expired");
        let Some(account) = account else { return bad_token() };
        let write = r.method != "GET";
        if write && account == "vikunja-scoped" {
            return bad_token();
        }
        // The permission in the project, and the user.
        let (permission, me) = match account {
            "vikunja-reader" => (0, 3),
            "vikunja-guest" => (-1, 3),
            _ => (2, 1),
        };
        if write && permission < 1 && path != "labels" {
            return fail(403, 1, "You're not allowed to do this.");
        }
        if write {
            self.writes += 1;
        }
        if write && self.drop {
            return if path.ends_with("/comments") {
                Response::of(201, &map([("id", 999.into())]))
            } else if path.ends_with("/tasks") && r.method == "POST" {
                Response::of(201, &map([("id", 101.into()), ("index", 1.into()), ("identifier", "GARDEN-1".into()), ("project_id", GARDEN.into())]))
            } else {
                ok(&map([]))
            };
        }
        let body = r.json();
        let part: Vec<&str> = path.split('/').collect();
        match part.as_slice() {
            ["token", "test"] => ok(&map([("message", "ok".into()), ("permissions", scopes(account != "vikunja-scoped"))])),
            ["user"] => ok(&person(me)),
            ["users"] => {
                let name = lower(&r.param("q"));
                self.page(r, people().into_iter().filter(|p| p.get("username").text() == name).collect())
            }
            ["labels"] if write => {
                self.labels.push(body.get("title").text().into());
                Response::of(201, &self.label(self.labels.len() as i64))
            }
            ["labels"] => {
                let name = r.param("q");
                self.page(r, (1..=self.labels.len() as i64).map(|id| self.label(id)).filter(|l| l.get("title").text().contains(&name)).collect())
            }
            ["projects"] if write => self.make_project(&body),
            ["projects"] => self.find_projects(r, permission),
            ["tasks"] if !write => {
                let filter = r.param("filter");
                if !matches!(filter.as_str(), "done = false" | "done = true") {
                    return fail(400, 4024, &format!("The filter expression '{filter}' is invalid: the fake knows only done = false and done = true"));
                }
                let done = filter == "done = true";
                self.page(r, self.tasks.iter().filter(|t| permission >= 0 && t.done == done).map(|t| self.view(t, false)).collect())
            }
            ["tasks", "bulk"] => self.change_task(&body),
            ["projects", project, "tasks", "by-index", index] => self.task_by_index(r, project, index, permission),
            ["projects", id, ..] if permission > 0 && self.made.contains_key(*id) => self.made_part(r, &part[1..], body),
            ["projects", id, ..] if *id != "7" || permission < 0 => hidden(),
            ["projects", _, "count"] => ok(&map([("tasks", self.tasks.len().into()), ("sub_projects", 0.into())])),
            ["projects", _] => ok(&self.project(permission)),
            ["projects", _, "users", "search"] => {
                let name = lower(&r.param("q"));
                self.page(r, people().into_iter().filter(|p| p.get("username").text().contains(&name) || lower(p.get("name").text()).contains(&name)).collect())
            }
            ["projects", _, "tasks"] if write => {
                let mut t = Task::new(self.new_id(), self.tasks.len() as i64 + 1, 1, 50);
                t.set(&body, &body.members().iter().map(|(k, _)| k.as_str()).collect::<Vec<_>>());
                let out = Response::of(201, &self.view(&t, false));
                self.tasks.push(t);
                out
            }
            ["projects", _, "views", "40", "buckets"] => self.page(r, self.buckets.clone()),
            ["projects", _, "views", "40", "buckets", column, "tasks"] => {
                let to = column.parse().unwrap_or(0);
                if !self.buckets.iter().any(|b| number(b.get("id")) == to) {
                    return fail(404, 10001, "This bucket does not exist.");
                }
                let Some(t) = self.by_id(number(body.get("task_id"))) else { return no_such_task() };
                (t.bucket, t.done) = (to, to == DONE_BUCKET);
                t.updated += 1;
                ok(&map([]))
            }
            ["tasks", id, rest @ ..] if !rest.is_empty() => {
                let id = id.parse().unwrap_or(0);
                if permission < 0 || self.by_id(id).is_none() {
                    return no_such_task();
                }
                self.task_part(r, id, rest, &body)
            }
            _ => no_such_page(),
        }
    }

    fn make_project(&mut self, body: &Value) -> Response {
        let id = self.new_id();
        let view = map([("id", BOARD.into()), ("title", "Kanban".into()), ("view_kind", "kanban".into()), ("bucket_configuration_mode", "manual".into()), ("done_bucket_id", 3.into())]);
        let mut o = map([
            ("id", id.into()),
            ("owner", person(1)),
            ("max_permission", 2.into()),
            ("views", vec![view].into_iter().collect()),
            ("columns", vec![column(1, "To-Do", 100), column(2, "Doing", 200), column(3, "Done", 300)].into_iter().collect()),
        ]);
        copy(&mut o, body);
        let out = Response::of(201, &o);
        self.made.insert(id.to_string(), o);
        out
    }

    fn find_projects(&self, r: &Wire, permission: i64) -> Response {
        let mut all = vec![map([("id", (-1).into()), ("title", "Favorites".into()), ("identifier", "".into())])];
        if permission >= 0 {
            all.push(self.project(permission));
            all.push(map([("id", 8.into()), ("title", "Kitchen".into()), ("identifier", "".into()), ("max_permission", permission.into())]));
        }
        all.extend(self.made.values().cloned());
        let name = lower(&r.param("q"));
        all.retain(|o| lower(&format!("{}{}", o.get("title").text(), o.get("identifier").text())).contains(&name));
        self.page(r, all)
    }

    fn change_task(&mut self, body: &Value) -> Response {
        let id = numbers(body.get("task_ids")).first().copied().unwrap_or(0);
        let Some(t) = self.by_id(id) else { return no_such_task() };
        t.set(body.get("values"), &body.get("fields").list().iter().map(Value::text).collect::<Vec<_>>());
        let changes = body.get("label_changes");
        for l in numbers(changes.get("add")) {
            if !t.labels.contains(&l) {
                t.labels.push(l);
            }
        }
        let off: BTreeSet<i64> = numbers(changes.get("remove")).into_iter().collect();
        t.labels.retain(|l| !off.contains(l));
        ok(&map([]))
    }

    fn task_by_index(&mut self, r: &Wire, project: &str, index: &str, permission: i64) -> Response {
        if project == "7" && permission < 0 {
            return hidden();
        }
        if !matches!(project, "GARDEN" | "7") || permission < 0 {
            return fail(404, 3001, "This project does not exist.");
        }
        let index = index.parse().unwrap_or(0);
        if let Some(to) = self.moved.get(&index) {
            return Response::status(307).with("Location", &format!("/api/v2/projects/{GARDEN}/tasks/by-index/{to}?{}", r.query));
        }
        let Some(t) = self.tasks.iter().find(|t| t.index == index) else { return no_such_task() };
        let mut o = self.view(t, false);
        o.set("max_permission", permission.into());
        ok(&o)
    }

    fn task_part(&mut self, r: &Wire, id: i64, part: &[&str], body: &Value) -> Response {
        let (next, refuse_files) = (self.next + 1, self.refuse_files);
        let Some(t) = self.by_id(id) else { return no_such_task() };
        match part {
            ["comments"] if r.method == "GET" => {
                let mut out = t.comments.clone();
                if r.param("order_by") == "desc" {
                    out.reverse();
                }
                self.page(r, out)
            }
            ["comments"] => {
                let c = note(next, 1, body.get("comment").text(), "2030-01-02T12:00:00Z");
                t.comments.push(c.clone());
                self.next = next;
                Response::of(201, &c)
            }
            ["comments", id] => {
                let Some(c) = t.comments.iter_mut().find(|c| number(c.get("id")).to_string() == *id) else {
                    return fail(404, 4015, "This task comment does not exist");
                };
                if r.method == "PUT" {
                    c.set("comment", body.get("comment").clone());
                }
                ok(c)
            }
            ["relations"] => {
                let l = Link { from: id, to: number(body.get("other_task_id")), kind: body.get("relation_kind").text().into() };
                if self.links.contains(&l) {
                    return fail(409, 4008, "The task relation already exists.");
                }
                self.links.push(l);
                Response::of(201, body)
            }
            ["attachments"] if refuse_files => {
                let error = map([("code", 4012.into()), ("message", "The task attachment is too large.".into())]);
                Response::of(201, &map([("success", Value::Null), ("errors", vec![error].into_iter().collect())]))
            }
            ["attachments"] => {
                let Some((name, data)) = upload(r) else { return fail(400, 0, "http: no such file") };
                t.files.insert(name, data);
                self.next = next;
                Response::of(201, &map([("success", vec![map([("id", next.into())])].into_iter().collect()), ("errors", Value::Null)]))
            }
            _ => no_such_page(),
        }
    }

    /// Answers for a project that a client made. The first part is its id.
    fn made_part(&mut self, r: &Wire, part: &[&str], mut body: Value) -> Response {
        if r.method == "DELETE" && part.len() == 1 {
            self.made.remove(part[0]);
            return Response::status(204);
        }
        let next = self.next + 1;
        let Some(o) = self.made.get_mut(part[0]) else { return hidden() };
        let mut columns = o.get("columns").list().to_vec();
        match part {
            [_, "count"] => ok(&map([("tasks", 0.into()), ("sub_projects", 0.into())])),
            [_] => {
                copy(o, &body);
                ok(o)
            }
            [_, "views", _, "buckets"] if r.method == "POST" => {
                body.set("id", next.into());
                columns.push(body.clone());
                o.set("columns", columns.into_iter().collect());
                self.next = next;
                Response::of(201, &body)
            }
            [_, "views", _, "buckets"] => self.page(r, columns),
            [_, "views", _, "buckets", id] => {
                for c in columns.iter_mut().filter(|c| number(c.get("id")).to_string() == *id) {
                    copy(c, &body);
                }
                o.set("columns", columns.into_iter().collect());
                ok(&body)
            }
            _ => no_such_page(),
        }
    }
}

fn find(raw: &[u8], part: &[u8]) -> Option<usize> {
    raw.windows(part.len()).position(|w| w == part)
}

/// The name and the content of the file in the form of an upload.
fn upload(r: &Wire) -> Option<(String, Vec<u8>)> {
    let boundary = r.headers.get("Content-Type").strip_prefix("multipart/form-data; boundary=")?;
    let start = r.body.strip_prefix(format!("--{boundary}\r\n").as_bytes())?;
    let head_end = find(start, b"\r\n\r\n")?;
    let head = String::from_utf8_lossy(&start[..head_end]).into_owned();
    let data = &start[head_end + 4..];
    let end = find(data, format!("\r\n--{boundary}--").as_bytes())?;
    let name = head.split_once("name=\"files\"; filename=\"")?.1.split("\"\r\n").next()?;
    Some((name.replace("\\\"", "\"").replace("\\\\", "\\"), data[..end].to_vec()))
}
