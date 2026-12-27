use docket_base::http::{Failure, LoseAnswers, Response, Transport, Wire};
use docket_base::{Answer, Code, Confirmer, Ctx, Error, Plan, Result};
use docket_core::testing::{contract, Fixture};
use docket_core::{Client, Fields, Issue, Service as _, Set, SharedService, Value};
use docket_vikunja::fake::{token, Server};
use docket_vikunja::{Config, Service};
use std::sync::{Arc, Mutex};

/// Keeps the requests where they leave the module.
struct Seen {
    inner: Arc<dyn Transport>,
    all: Mutex<Vec<Wire>>,
}

impl Seen {
    fn new(s: &Server) -> Arc<Seen> {
        Arc::new(Seen { inner: s.config("vikunja").transport.unwrap(), all: Mutex::default() })
    }

    /// The writes in one line each: method, path, query and body.
    fn writes(&self) -> Vec<String> {
        let all = self.all.lock().unwrap();
        all.iter().filter(|r| r.method != "GET").map(|r| format!("{} {}?{} {}", r.method, r.path, r.query, String::from_utf8_lossy(&r.body))).collect()
    }
}

impl Transport for Seen {
    fn send(&self, ctx: &Ctx, r: &Wire) -> std::result::Result<Response, Failure> {
        self.all.lock().unwrap().push(r.clone());
        self.inner.send(ctx, r)
    }
}

fn open(c: Config) -> Service {
    Service::new(c).unwrap()
}

struct Yes;

impl Confirmer for Yes {
    fn confirm(&self, _: &Ctx, _: &Plan) -> Result<Answer> {
        Ok(Answer { yes: true, reason: String::new() })
    }
}

fn client(c: Config) -> Client {
    Client::new(Arc::new(open(c)), docket_core::Config { confirm: Some(Arc::new(Yes)), ..docket_core::Config::default() }).unwrap()
}

fn set(pairs: &[(&str, &[&str])]) -> Set {
    pairs.iter().map(|(k, v)| (k.to_string(), v.iter().map(|v| v.to_string()).collect())).collect()
}

fn title(text: &str) -> Fields {
    [("title".to_string(), Value::text(text))].into()
}

#[track_caller]
fn want<T>(out: Result<T>, code: Code, text: &str) -> Error {
    let e = out.err().expect("a refusal");
    let r = e.refusal().expect("a refusal");
    assert!(r.code == code && r.text().contains(text), "{}", r.text());
    e
}

#[test]
fn the_contract() {
    contract(&|| {
        let s = Server::new();
        let seen = Seen::new(&s);
        let lose = LoseAnswers::new(seen.clone(), |r| r.method != "GET");
        let through = |account: &str| -> SharedService { Arc::new(open(Config { transport: Some(lose.clone()), ..s.config(account) })) };
        let (dropper, changer) = (s.clone(), s.clone());
        Fixture {
            service: through("vikunja"),
            reader: through("vikunja-reader"),
            guest: through("vikunja-guest"),
            issue: "GARDEN-1",
            other: "GARDEN-2",
            missing: "GARDEN-99",
            project: "GARDEN",
            kind: "",
            creates: true,
            new_project: "ORCHARD",
            to: "In Review",
            move_set: Set::new(),
            relation: "blocking",
            back: "blocked",
            own_comment: "2",
            other_comment: "1",
            person: "ben",
            several: "ben",
            query: "done = false",
            writes: Box::new(move || seen.writes().len()),
            more: vec![("create", 1)],
            drop: Box::new(move || dropper.drop_writes()),
            lose: Box::new(move || lose.start()),
            change: Box::new(move |key, field, value| changer.change(key, field, value)),
            secret: token("vikunja"),
        }
    });
}

const SHOWN: &str = r#"GARDEN-1: The hose leaks
https://tasks.example/tasks/101
  -, status In Progress, updated 2030-01-02T10:00:00Z
  reporter: Ben Demo (ben), created 2030-01-01T08:00:00Z
  labels: needs docs
  assignee: Ana Demo (ana)
  due_date: -
  end_date: -
  percent_done: -
  priority: 4
  start_date: -
  can move to "To Do" ("To Do", id 40/50)
  can move to "In Review" ("In Review", id 40/52)
  can move to "Done" ("Done", id 40/53)

Water runs out at the tap.

--- Ben Demo, 2030-01-02T09:00:00Z, id 1
I saw it too.

--- Ana Demo, 2030-01-02T09:30:00Z, id 2
A new ring is on the way.
"#;

#[test]
fn show() {
    let (s, ctx) = (Server::new(), Ctx::background());
    assert_eq!(client(s.config("vikunja")).show(&ctx, "GARDEN-1", true).unwrap().text(), SHOWN);
    // The number of the project works too, and the answer has the identifier. An old key finds the task after a move.
    s.renumber(2, 5);
    for (key, now) in [("7-1", "GARDEN-1"), ("GARDEN-2", "GARDEN-5")] {
        assert_eq!(client(s.config("vikunja")).show(&ctx, key, false).unwrap().key, now);
    }
}

#[test]
fn a_token_without_the_permission() {
    let (s, ctx) = (Server::new(), Ctx::background());
    want(client(s.config("vikunja-scoped")).plan_comment(&ctx, "GARDEN-1", "x"), Code::MissingPermission, "missing: tasks_comments.create");
    want(client(s.config("vikunja-expired")).check(&ctx, ""), Code::TokenRejected, "did not accept the token");
}

/// The server gives the same 401 for a wrong token and for one without the permission.
#[test]
fn a_401_names_the_missing_permission() {
    let (s, ctx) = (Server::new(), Ctx::background());
    let scoped = open(s.config("vikunja-scoped"));
    let e = want(scoped.editor().unwrap().edit(&ctx, "GARDEN-1", &title("x"), &[], &[]), Code::MissingPermission, "missing: tasks.update_bulk");
    assert_eq!(e.refusal().unwrap().http_status, 401);
    let e = want(open(s.config("vikunja-expired")).account(&ctx), Code::TokenRejected, "did not accept the token");
    assert!(!format!("{e:?}").contains(&token("")));
}

#[test]
fn no_history() {
    want(client(Server::new().config("vikunja")).changelog(&Ctx::background(), "GARDEN-1", &[]), Code::ServiceRefused, "Vikunja keeps no history of a task");
}

#[test]
fn states() {
    let (s, ctx) = (Server::new(), Ctx::background());
    let c = client(s.config("vikunja"));
    let go = |to: &str| -> Issue {
        let p = c.plan_move(&ctx, "GARDEN-1", to, &Set::new()).unwrap();
        let w = c.apply(&ctx, &p).unwrap();
        assert!(w.different.is_empty() && w.status == to, "{w:?}");
        c.show(&ctx, "GARDEN-1", false).unwrap()
    };
    go("In Review");
    assert_eq!(go("Done").moves.len(), 3);
    go("To Do");
    s.hide_board();
    let i = go("done");
    assert!(i.moves.len() == 1 && i.moves[0].to == "open", "{:?}", i.moves);
    go("open");
}

#[test]
fn edit() {
    let (s, ctx) = (Server::new(), Ctx::background());
    let c = client(s.config("vikunja"));
    let all = set(&[("due_date", &["2030-01-31"]), ("percent_done", &["50"]), ("priority", &["2"]), ("assignee", &["@Ana Demo", "ben"])]);
    let p = c.plan_edit(&ctx, "GARDEN-1", &all, &["a new label".into()], &["needs docs".into()]).unwrap();
    let w = c.apply(&ctx, &p).unwrap();
    let i = w.issue.as_ref().unwrap();
    assert!(w.different.is_empty(), "{w:?}");
    assert_eq!((i.value("due_date").to_string().as_str(), i.value("assignee").to_string().as_str()), ("2030-01-31", "Ana Demo (ana), Ben Demo (ben)"));
    let p = c.plan_edit(&ctx, "GARDEN-1", &set(&[("due_date", &[""]), ("assignee", &[""]), ("priority", &[""])]), &[], &[]).unwrap();
    assert!(c.apply(&ctx, &p).unwrap().different.is_empty());
    for bad in ["9", "1.5", "-1"] {
        want(c.plan_edit(&ctx, "GARDEN-1", &set(&[("priority", &[bad])]), &[], &[]), Code::InvalidInput, "priority must be a");
    }
}

#[test]
fn one_request_changes_a_task() {
    let (s, ctx) = (Server::new(), Ctx::background());
    let seen = Seen::new(&s);
    let v = open(Config { transport: Some(seen.clone()), ..s.config("vikunja") });
    let mut all = title("a <b>");
    all.insert("description".into(), Value::text("one <b>\ntwo"));
    all.insert("due_date".into(), Value::text("2030-01-31"));
    all.insert("percent_done".into(), Value::text("33"));
    all.insert("start_date".into(), Value::default());
    v.editor().unwrap().edit(&ctx, "GARDEN-1", &all, &["needs docs".into()], &[]).unwrap();
    v.commenter().unwrap().add(&ctx, "GARDEN-1", "x").unwrap();
    // Without a description the server must not write the present one back from Markdown, so this request does not ask for it.
    v.project_creator().unwrap().create(&ctx, &docket_core::NewProject { key: "ORCHARD".into(), title: "O".into(), ..Default::default() }).unwrap();
    v.project_editor().unwrap().edit(&ctx, "ORCHARD", Some("P"), None).unwrap();
    assert_eq!(
        seen.writes(),
        [
            r#"PUT /api/v2/tasks/bulk?format=markdown {"fields":["title","description","due_date","start_date","percent_done"],"label_changes":{"add":[1],"remove":null},"task_ids":[101],"values":{"description":"one \u0026lt;b\u003e  \ntwo","due_date":"2030-01-31T12:00:00Z","percent_done":0.33,"start_date":null,"title":"a \u003cb\u003e"}}"#,
            r#"POST /api/v2/tasks/101/comments?format=markdown {"comment":"x"}"#,
            r#"POST /api/v2/projects?format=markdown {"description":"","identifier":"ORCHARD","title":"O"}"#,
            r#"PATCH /api/v2/projects/902? {"title":"P"}"#,
        ]
    );
}

#[test]
fn files() {
    let (s, ctx) = (Server::new(), Ctx::background());
    let v = open(s.config("vikunja"));
    let a = v.attacher().unwrap();
    assert_eq!(a.limit(&ctx).unwrap(), 20 << 20);
    a.attach(&ctx, "GARDEN-1", "a \"b\"\\ü.txt", b"one\r\n\x00two").unwrap();
    assert_eq!(s.files("GARDEN-1")["a \"b\"\\ü.txt"], b"one\r\n\x00two");
    s.refuse_files();
    want(a.attach(&ctx, "GARDEN-1", "a.txt", b"x"), Code::TooLarge, "larger than the server allows");
}

#[test]
fn pages() {
    let (s, ctx) = (Server::new(), Ctx::background());
    s.set_page(1);
    let c = client(s.config("vikunja"));
    let r = c.search(&ctx, "done = false", 0, &[]).unwrap();
    assert!(r.issues.len() == 2 && !r.more, "{r:?}");
    let r = c.search(&ctx, "done = false", 1, &[]).unwrap();
    assert!(r.issues.len() == 1 && r.more, "{r:?}");
    want(c.search(&ctx, "x =", 0, &[]), Code::InvalidInput, "is invalid");
}

/// Gives one answer in place of the right one, for the request with this number and this end of the path.
struct Wrong(Arc<dyn Transport>, &'static str, usize, &'static str, Mutex<usize>);

impl Transport for Wrong {
    fn send(&self, ctx: &Ctx, r: &Wire) -> std::result::Result<Response, Failure> {
        if r.path.ends_with(self.1) {
            let mut n = self.4.lock().unwrap();
            *n += 1;
            if *n == self.2 {
                return Ok(Response { status: 200, body: self.3.into(), ..Response::default() });
            }
        }
        self.0.send(ctx, r)
    }
}

/// An answer that lacks its list or the number of a task must not look like an empty result or like half a list. The server is written in Go,
/// so null is an empty list.
#[test]
fn an_answer_without_its_list() {
    type Ask = fn(&Client) -> Result<usize>;
    let search: Ask = |c| c.search(&Ctx::background(), "done = false", 0, &[]).map(|r| r.issues.len());
    let projects: Ask = |c| c.projects(&Ctx::background()).map(|r| r.projects.len());
    let comments: Ask = |c| c.show(&Ctx::background(), "GARDEN-1", true).map(|i| i.comments.len());
    let ask = |path, page, body, f: Ask| {
        let s = Server::new();
        s.set_page(1);
        let transport: Arc<dyn Transport> = Arc::new(Wrong(s.config("vikunja").transport.unwrap(), path, page, body, Mutex::default()));
        f(&client(Config { transport: Some(transport), ..s.config("vikunja") }))
    };
    for (path, f) in [("/api/v2/tasks", search), ("/api/v2/projects", projects), ("/comments", comments)] {
        for page in [1, 2] {
            want(ask(path, page, "{}", f), Code::ServiceUnavailable, "has another form than docket knows");
        }
        assert_eq!(ask(path, 1, r#"{"items":null,"total_pages":0}"#, f).unwrap(), 0, "{path}");
    }
    want(ask("/api/v2/tasks", 1, r#"{"items":[{"id":1,"title":"x"}],"total_pages":1}"#, search), Code::ServiceUnavailable, "has another form");
    want(ask("/by-index/1", 1, "{}", comments), Code::ServiceUnavailable, "has another form");
    want(ask("/api/v2/projects", 1, r#"{"items":[{"title":"x"}],"total_pages":1}"#, projects), Code::ServiceUnavailable, "has another form");
}

#[test]
fn projects() {
    let ctx = Ctx::background();
    let c = client(Server::new().config("vikunja"));
    assert_eq!(c.projects(&ctx).unwrap().text(), "GARDEN  [admin]  Garden\n8  [admin]  Kitchen\n");
    let text = c.project(&ctx, "GARDEN").unwrap().text();
    assert!(text.contains("  statuses: To Do, In Progress, In Review, Done\n") && text.contains("  board: Kanban\n"), "{text}");
}

#[test]
fn read_only() {
    let (s, ctx) = (Server::new(), Ctx::background());
    let v = open(Config { read_only: true, ..s.config("vikunja") });
    want(v.commenter().unwrap().add(&ctx, "GARDEN-1", "x"), Code::RuleViolation, "only for reading");
    want(v.editor().unwrap().edit(&ctx, "GARDEN-1", &title("x"), &["new".into()], &[]), Code::RuleViolation, "only for reading");
    assert_eq!(s.writes(), 0);
}

#[test]
fn a_token_is_needed() {
    want(Service::new(Config { address: "https://a.example".into(), ..Config::default() }), Code::TokenMissing, "no token source");
    want(Service::new(Config { address: "http://a.example".into(), ..Server::new().config("vikunja") }), Code::InvalidInput, "plain http");
}

#[test]
fn the_forms_of_a_key() {
    let i = open(Server::new().config("vikunja")).info();
    for (key, project) in [
        ("GARDEN-1", Some("GARDEN")),
        ("7-12", Some("7")),
        ("A_1-9", Some("A_1")),
        ("garden-1", None),
        ("G-0", None),
        ("07-1", None),
        ("ABCDEFGHIJK-1", None),
        ("A-1-2", None),
        ("A-1\n", None),
        ("-1", None),
    ] {
        assert_eq!((i.key.0)(key), project, "{key:?}");
    }
    for (label, fits) in [("needs docs", true), ("x", true), ("", false), (" x", false), ("x ", false), ("a\nb", false)] {
        assert_eq!((i.label.0)(label), fits, "{label:?}");
    }
}
