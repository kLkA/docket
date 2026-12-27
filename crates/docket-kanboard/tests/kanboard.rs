use docket_base::http::{self, LoseAnswers, Response, Transport, Wire};
use docket_base::{Answer, Can, Code, Confirmer, Ctx, Plan, Result};
use docket_core::testing::{contract, Fixture};
use docket_core::{Client, CommentReader, Fields, NewIssue, NewProject, ProjectReader, Searcher, Service as _, Set, Value, Written};
use docket_kanboard::fake::{token, Server, ACCOUNTS};
use docket_kanboard::{load_pairs, parse_pairs, Config, Pair, Service};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

/// Every call is a POST, so the body says what it is.
fn is_write(r: &Wire) -> bool {
    let body = String::from_utf8_lossy(&r.body);
    !body.contains(r#""method":"get"#) && !body.contains(r#""method":"search"#)
}

/// Counts the writes where they leave the module.
struct Count {
    inner: Arc<dyn Transport>,
    writes: AtomicUsize,
}

impl Transport for Count {
    fn send(&self, ctx: &Ctx, r: &Wire) -> std::result::Result<Response, http::Failure> {
        if is_write(r) {
            self.writes.fetch_add(1, Ordering::SeqCst);
        }
        self.inner.send(ctx, r)
    }
}

#[test]
fn the_contract() {
    contract(&|| {
        let s = Server::new();
        let lose = LoseAnswers::new(Arc::new(http::Fake(Arc::new(s.clone()))), is_write);
        let count = Arc::new(Count { inner: lose.clone(), writes: AtomicUsize::new(0) });
        let of = |account: &str| Arc::new(open(Config { transport: Some(count.clone()), ..s.config(account) }));
        let (service, reader, guest) = (of("kanboard"), of("kanboard-reader"), of("kanboard-guest"));
        let (dropping, changing) = (s.clone(), s.clone());
        Fixture {
            service,
            reader,
            guest,
            issue: "GARDEN-31",
            other: "GARDEN-32",
            missing: "GARDEN-99",
            project: "GARDEN",
            kind: "",
            creates: true,
            new_project: "ORCHARD",
            to: "In Review",
            move_set: Set::new(),
            relation: "blocks",
            back: "is blocked by",
            own_comment: "42",
            other_comment: "41",
            person: "2",
            several: "ben",
            query: "status:open",
            writes: Box::new(move || count.writes.load(Ordering::SeqCst)),
            more: vec![],
            drop: Box::new(move || dropping.drop_writes()),
            lose: Box::new(move || lose.start()),
            change: Box::new(move |key, field, value| changing.change(key, field, value)),
            secret: token("kanboard").into(),
        }
    });
}

fn open(cfg: Config) -> Service {
    Service::new(cfg).unwrap()
}

struct Yes;

impl Confirmer for Yes {
    fn confirm(&self, _: &Ctx, _: &Plan) -> Result<Answer> {
        Ok(Answer { yes: true, reason: String::new() })
    }
}

fn client(cfg: Config) -> Client {
    Client::new(Arc::new(open(cfg)), docket_core::Config { confirm: Some(Arc::new(Yes)), ..Default::default() }).unwrap()
}

#[track_caller]
fn want<T>(r: Result<T>, code: Code, text: &str) {
    let Err(e) = r else { panic!("no error, want {code} with {text:?}") };
    let shown = e.refusal().map(|r| r.text()).unwrap_or_default();
    assert!(e.code() == Some(code) && shown.contains(text), "got {e}\n{shown}, want {code} with {text:?}");
    assert!(!format!("{e:?}").contains(token("")), "the token is in the error");
}

#[track_caller]
fn apply(c: &Client, p: Result<Plan>) -> Written {
    let w = c.apply(&ctx(), &p.unwrap()).unwrap();
    assert!(w.different.is_empty() && w.note.is_empty(), "{w:?}");
    w
}

fn ctx() -> Ctx {
    Ctx::background()
}

fn set(values: &[(&str, &str)]) -> Set {
    values.iter().map(|(k, v)| (k.to_string(), vec![v.to_string()])).collect()
}

fn fields(values: &[(&str, &str)]) -> Fields {
    values.iter().map(|(k, v)| (k.to_string(), Value::text(*v))).collect()
}

fn text(i: &docket_core::Issue, field: &str) -> String {
    i.value(field).to_string()
}

/// The board gives an empty text for the reference, and no value at all for the others.
#[test]
fn an_empty_field_in_json() {
    let i = client(Server::new().config("kanboard")).show(&ctx(), "GARDEN-31", false).unwrap().to_json();
    let fields = i.get("fields");
    assert_eq!((fields.get("reference").plain(), fields.get("category").plain()), ("null".into(), "[]".into()));
}

#[test]
fn show() {
    let i = client(Server::new().config("kanboard")).show(&ctx(), "GARDEN-31", true).unwrap();
    assert_eq!(
        i.text(),
        r#"GARDEN-31: The hose leaks
https://board.example/task/31
  -, status In Progress, updated 2030-01-02T10:00:00Z
  reporter: Ben Demo (2), created 2030-01-01T08:00:00Z
  labels: needs docs
  assignee: Ana Demo (1)
  category: -
  due_date: -
  priority: 2
  reference: -
  score: -
  start_date: -
  can move to "To Do" ("To Do", id 20)
  can move to "In Review" ("In Review", id 22)
  can move to "Done" ("Done", id 23)
  can move to "closed" ("close", id close)

Water runs out at the tap.

--- Ben Demo, 2030-01-02T10:00:00Z, id 41
I saw it too.

--- Ana Demo, 2030-01-02T10:00:00Z, id 42
A new ring is on the way.
"#
    );
}

/// The number of a task is enough for the server, so docket compares the project itself.
#[test]
fn a_key_with_another_project() {
    let s = open(Server::new().config("kanboard"));
    assert_eq!(s.issue(&ctx(), "7-31").unwrap().key, "GARDEN-31");
    want(s.issue(&ctx(), "KITCHEN-31"), Code::NotFound, "use GARDEN-31");
    want(s.issue(&ctx(), "GARDEN-99"), Code::NotVisibleOrNotFound, "GARDEN-99 does not exist");
    want(s.issue(&ctx(), "garden-31"), Code::InvalidInput, "is not the key of a task");
}

#[test]
fn edit() {
    let c = client(Server::new().config("kanboard"));
    let values = set(&[("due_date", "2030-07-31"), ("priority", "3"), ("assignee", "@Ben Demo"), ("category", "seeds"), ("reference", "A-1"), ("score", "5")]);
    let i = apply(&c, c.plan_edit(&ctx(), "GARDEN-31", &values, &["a new label".into()], &["needs docs".into()])).issue.unwrap();
    assert_eq!((text(&i, "due_date").as_str(), text(&i, "category").as_str(), i.labels), ("2030-07-31", "Seeds", vec!["a new label".to_string()]));
    apply(&c, c.plan_edit(&ctx(), "GARDEN-31", &set(&[("due_date", ""), ("assignee", ""), ("category", "")]), &[], &[]));
    want(c.plan_edit(&ctx(), "GARDEN-31", &set(&[("priority", "1.5")]), &[], &[]), Code::InvalidInput, "whole number");
    let p = c.plan_edit(&ctx(), "GARDEN-31", &set(&[("category", "Stones")]), &[], &[]);
    want(p.and_then(|p| c.apply(&ctx(), &p)), Code::InvalidInput, "use one of: Water, Seeds");
}

/// The writes of the module without the client.
#[test]
fn direct_writes() {
    let fake = Server::new();
    let s = open(fake.config("kanboard"));
    let ctx = ctx();
    let values = fields(&[("due_date", "2030-07-31"), ("start_date", "2030-01-15"), ("priority", "3"), ("category", "seeds"), ("score", "5")]);
    s.editor().unwrap().edit(&ctx, "GARDEN-31", &values, &["new".into()], &["needs docs".into()]).unwrap();
    let i = s.issue(&ctx, "GARDEN-31").unwrap();
    for (name, value) in [("due_date", "2030-07-31"), ("start_date", "2030-01-15"), ("priority", "3"), ("category", "Seeds"), ("score", "5"), ("labels", "new"), ("title", "The hose leaks")] {
        assert_eq!(text(&i, name), value, "{name}");
    }
    want(s.editor().unwrap().edit(&ctx, "GARDEN-31", &fields(&[("category", "Stones")]), &[], &[]), Code::InvalidInput, "use one of: Water, Seeds");
    want(s.check_values(&fields(&[("priority", "1.5")])), Code::InvalidInput, "whole number");

    let m = s.mover().unwrap();
    let all = m.moves(&ctx, "GARDEN-31").unwrap();
    assert_eq!(all.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(), ["20", "22", "23", "close"]);
    m.make(&ctx, "GARDEN-31", &all[1], &Fields::new()).unwrap();
    assert_eq!(s.issue(&ctx, "GARDEN-31").unwrap().status, "In Review");
    m.make(&ctx, "GARDEN-31", &all[3], &Fields::new()).unwrap();
    assert_eq!(s.issue(&ctx, "GARDEN-31").unwrap().status, "closed");
    let open = m.moves(&ctx, "GARDEN-31").unwrap();
    assert_eq!((open.len(), open[0].to.as_str()), (1, "In Review"));
    m.make(&ctx, "GARDEN-31", &open[0], &Fields::new()).unwrap();

    let blocks = s.linker().unwrap().relations(&ctx).unwrap().into_iter().find(|r| r.text == "blocks").unwrap();
    s.linker().unwrap().link(&ctx, "GARDEN-31", &blocks, "GARDEN-32").unwrap();
    let back = &s.issue(&ctx, "GARDEN-32").unwrap().links[0];
    assert_eq!((back.relation.as_str(), back.key.as_str(), back.status.as_str()), ("is blocked by", "GARDEN-31", "In Review"));

    let id = s.commenter().unwrap().add(&ctx, "GARDEN-31", "one\r\ntwo").unwrap();
    assert_eq!(s.comments().unwrap().comment(&ctx, "GARDEN-31", &id).unwrap().body, "one\ntwo");
    s.commenter().unwrap().edit(&ctx, "GARDEN-31", &id, "three").unwrap();
    let (list, _) = s.comments().unwrap().list(&ctx, "GARDEN-31").unwrap();
    assert_eq!((list.len(), list[2].body.as_str(), list[2].author.as_str()), (3, "three", "Ana Demo"));
    let n = fake.writes();
    want(s.commenter().unwrap().edit(&ctx, "GARDEN-32", &id, "x"), Code::NotFound, "of GARDEN-32 does not exist");
    assert_eq!(fake.writes(), n);

    s.attacher().unwrap().attach(&ctx, "GARDEN-31", "a.bin", &[0, 255, 7]).unwrap();
    assert_eq!(fake.files("GARDEN-31")["a.bin"], [0, 255, 7]);

    let key = s.creator().unwrap().create(&ctx, "GARDEN", &Default::default(), &fields(&[("title", "x")]), &["l".into()]).unwrap();
    let i = s.issue(&ctx, &key).unwrap();
    assert_eq!((i.title.as_str(), i.labels.join(",").as_str()), ("x", "l"));
}

#[test]
fn close() {
    let c = client(Server::new().config("kanboard"));
    assert_eq!(apply(&c, c.plan_move(&ctx(), "GARDEN-31", "closed", &Set::new())).status, "closed");
    apply(&c, c.plan_move(&ctx(), "GARDEN-31", "In Progress", &Set::new()));
}

fn with_pairs(s: &Server) -> Config {
    Config { pairs: [("estimate".to_string(), Pair { key: "est".into(), kind: "number".into() })].into(), ..s.config("kanboard") }
}

#[test]
fn pairs_of_the_module() {
    let fake = Server::new();
    let s = open(with_pairs(&fake));
    let editor = s.editor().unwrap();
    editor.edit(&ctx(), "GARDEN-31", &fields(&[("estimate", "5")]), &[], &[]).unwrap();
    assert_eq!((text(&s.issue(&ctx(), "GARDEN-31").unwrap(), "estimate").as_str(), fake.pairs("GARDEN-31")["est"].as_str()), ("5", "5"));
    let found = s.searcher().unwrap().search(&ctx(), "status:open", 1).unwrap();
    assert_eq!((found.more, text(&found.issues[0], "estimate").as_str()), (true, "5"));
    let both = fields(&[("estimate", "6"), ("priority", "1")]);
    want(s.check_values(&both), Code::InvalidInput, "only in two requests");
    want(editor.edit(&ctx(), "GARDEN-31", &both, &[], &[]), Code::InvalidInput, "only in two requests");
    let key = s.creator().unwrap().create(&ctx(), "GARDEN", &Default::default(), &fields(&[("title", "x"), ("estimate", "7")]), &[]).unwrap();
    assert_eq!(fake.pairs(&key)["est"], "7");
}

#[test]
fn pairs() {
    let s = Server::new();
    let c = client(Config { pairs: parse_pairs(b"estimate: {key: est, type: number}\n").unwrap(), ..s.config("kanboard") });
    let w = apply(&c, c.plan_edit(&ctx(), "GARDEN-31", &set(&[("estimate", "5")]), &[], &[]));
    assert_eq!((text(&w.issue.unwrap(), "estimate").as_str(), s.pairs("GARDEN-31")["est"].as_str()), ("5", "5"));
    want(c.plan_edit(&ctx(), "GARDEN-31", &set(&[("estimate", "many")]), &[], &[]), Code::InvalidInput, "is not a number");
    want(c.plan_edit(&ctx(), "GARDEN-31", &set(&[("estimate", "6"), ("priority", "1")]), &[], &[]), Code::InvalidInput, "only in two requests");
    let n = NewIssue { project: "GARDEN".into(), set: set(&[("title", "x"), ("estimate", "7")]), ..NewIssue::default() };
    assert_eq!(s.pairs(&apply(&c, c.plan_create(&ctx(), &n)).key)["est"], "7");
}

#[test]
fn files_with_pairs() {
    for bad in ["title: {key: a, type: text}", "a: {type: text}", "a: {key: x, type: person}", "a: {key: x, type: text}\nb: {key: x, type: text}", "a: {id: x}", "a: ["] {
        want(parse_pairs(bad.as_bytes()), Code::InvalidInput, "correct the file with the pairs");
    }
    assert!(parse_pairs(b"").unwrap().is_empty());
    want(load_pairs("/no/such/file"), Code::InvalidInput, "read the file /no/such/file");
}

#[test]
fn a_member() {
    let s = open(Server::new().config("kanboard-member"));
    want(s.linker().unwrap().relations(&ctx()), Code::MissingPermission, "missing: app-admin");
    s.commenter().unwrap().add(&ctx(), "GARDEN-31", "x").unwrap();
    let r = s.rights(&ctx(), "GARDEN", "").unwrap();
    assert_eq!(r.granted, ["app-user", "project-member"]);
    let can = |name: &str| r.abilities.iter().find(|a| a.name == name).unwrap().can;
    assert_eq!((can("comment"), can("link"), can("edit-project"), can("create-project")), (Can::Yes, Can::No, Can::No, Can::No));
}

#[test]
fn accounts() {
    let s = Server::new();
    want(open(s.config("kanboard-expired")).account(&ctx()), Code::TokenRejected, "locks the account");
    want(open(s.config("kanboard-guest")).issue(&ctx(), "GARDEN-31"), Code::NotVisibleOrNotFound, "may not see it");
    let reader = open(s.config("kanboard-reader"));
    want(reader.commenter().unwrap().add(&ctx(), "GARDEN-31", "x"), Code::NotVisibleOrNotFound, "may not see it");
    assert_eq!((s.writes(), ACCOUNTS.len()), (0, 5));
    want(Service::new(Config { user: "jsonrpc".into(), ..s.config("kanboard") }), Code::InvalidInput, "the whole application");
    want(Service::new(Config { user: "a:b".into(), ..s.config("kanboard") }), Code::InvalidInput, "it has a colon");
    want(Service::new(Config { token: None, ..s.config("kanboard") }), Code::TokenMissing, "no token source");
    want(Service::new(Config { address: "http://board.example".into(), ..s.config("kanboard") }), Code::InvalidInput, "use https");
    assert_eq!(open(Config { address: "https://board.example/x/jsonrpc.php/".into(), ..s.config("kanboard") }).endpoint(), "https://board.example/x");
}

#[test]
fn a_write_without_a_reason() {
    let s = Server::new();
    let k = open(s.config("kanboard"));
    s.fail_writes();
    want(k.commenter().unwrap().add(&ctx(), "GARDEN-31", "x"), Code::ServiceRefused, "it gives no reason");
}

#[test]
fn only_for_reading() {
    let s = Server::new();
    let k = open(Config { read_only: true, ..s.config("kanboard") });
    let ctx = ctx();
    want(k.commenter().unwrap().add(&ctx, "GARDEN-31", "x"), Code::RuleViolation, "only for reading");
    want(k.project_creator().unwrap().create(&ctx, &NewProject { key: "NEW".into(), ..NewProject::default() }), Code::RuleViolation, "only for reading");
    want(k.project_remover().unwrap().remove(&ctx, "GARDEN"), Code::RuleViolation, "only for reading");
    assert_eq!(s.writes(), 0);
    assert!(k.issue(&ctx, "GARDEN-31").is_ok());
}

/// Answers every request with one status and one body.
fn fixed(status: u16, body: &'static str) -> Service {
    let answer = move |_: &Wire| Response { status, body: body.into(), ..Response::default() };
    open(Config { transport: Some(Arc::new(http::Fake(Arc::new(answer)))), ..Server::new().config("kanboard") })
}

#[test]
fn answers_of_the_server() {
    let ctx = ctx();
    for (status, body, code, text) in [
        (429, "", Code::RateLimited, "too many calls"),
        (413, "", Code::TooLarge, "smaller"),
        (404, "", Code::ServiceRefused, "no API at this address"),
        (502, "<html>", Code::ServiceUnavailable, "failed on its side (502)"),
        (200, "<html>", Code::ServiceUnavailable, "not an answer of the API"),
        (200, r#"{"id":1,"result":[1]}"#, Code::ServiceUnavailable, "the answer of getMe has another form"),
        (200, r#"{"id":1,"result":false}"#, Code::TokenRejected, "gave no account"),
        (200, r#"{"id":null,"error":{"code":-32601,"message":"Method not found"}}"#, Code::ServiceRefused, "Kanboard refused getMe: Method not found"),
        (200, r#"[]"#, Code::ServiceUnavailable, "gave no answer for getMe"),
        (403, r#"{"id":1,"error":{"code":403,"message":"Forbidden"}}"#, Code::NoAccess, "to use getMe"),
    ] {
        want(fixed(status, body).account(&ctx), code, text);
    }
    // The answer of a write that nobody can read says nothing about the write.
    let new = NewProject { key: "NEW".into(), ..NewProject::default() };
    for (status, body) in [(500, ""), (200, "<html>")] {
        want(fixed(status, body).project_creator().unwrap().create(&ctx, &new), Code::OutcomeUnknown, "read the issue");
    }
}

/// An answer without a result is no empty result.
#[test]
fn an_answer_without_a_result() {
    for (status, body) in [(200, "{}"), (400, "{}"), (409, r#"{"jsonrpc":"2.0","id":1}"#)] {
        let s = fixed(status, body);
        for r in [s.search(&ctx(), "status:open", 5).map(drop), ProjectReader::list(&s, &ctx()).map(drop), s.issue(&ctx(), "GARDEN-31").map(drop), s.account(&ctx()).map(drop)] {
            want(r, Code::ServiceUnavailable, "has another form than docket knows");
        }
    }
    want(CommentReader::list(&fixed(200, r#"{"id":1,"result":null}"#), &ctx(), "GARDEN-31"), Code::NotVisibleOrNotFound, "does not exist");
}

#[test]
fn an_unknown_time_zone() {
    let s = Server::new();
    let answer = move |r: &Wire| {
        let mut out = http::Handler::handle(&s, r);
        out.body = String::from_utf8(out.body).unwrap().replace("Europe/Berlin", "Europe/Nowhere").into();
        out
    };
    let k = open(Config { transport: Some(Arc::new(http::Fake(Arc::new(answer)))), ..Server::new().config("kanboard") });
    want(k.issue(&ctx(), "GARDEN-31"), Code::ServiceUnavailable, "this computer does not know the time zone Europe/Nowhere of the server");
    want(k.issue(&ctx(), "GARDEN-31"), Code::ServiceUnavailable, "the package tzdata");
}

/// One request reads a task with its project, and a trace shows the names of the calls and never the token.
#[test]
fn requests() {
    let fake = Server::new();
    let seen = Arc::new(Mutex::new(vec![]));
    let (log, lines) = (seen.clone(), Arc::new(Mutex::new(String::new())));
    let answer = move |r: &Wire| {
        log.lock().unwrap().push(format!("{} {}?{} {}", r.method, r.path, r.query, String::from_utf8_lossy(&r.body)));
        http::Handler::handle(&fake, r)
    };
    let trace = lines.clone();
    let k = open(Config { transport: Some(Arc::new(http::Fake(Arc::new(answer)))), trace: Some(Arc::new(move |t| *trace.lock().unwrap() += &format!("{t}\n"))), ..Server::new().config("kanboard") });
    k.issue(&ctx(), "GARDEN-31").unwrap();
    let seen = seen.lock().unwrap();
    assert_eq!(seen.len(), 2);
    assert_eq!(
        seen[0],
        r#"POST /jsonrpc.php?getProjectByIdentifier=&getTask= [{"id":1,"jsonrpc":"2.0","method":"getTask","params":{"task_id":31}},{"id":2,"jsonrpc":"2.0","method":"getProjectByIdentifier","params":{"identifier":"GARDEN"}}]"#
    );
    let lines = lines.lock().unwrap();
    assert!(lines.starts_with("POST /jsonrpc.php?getProjectByIdentifier,getTask 200 ") && !lines.contains(token("")), "{lines}");
}

#[test]
fn projects() {
    let s = open(Server::new().config("kanboard"));
    assert_eq!(s.projects().unwrap().list(&ctx()).unwrap().text(), "GARDEN  [admin]  Garden\n");
    let p = s.projects().unwrap().project(&ctx(), "GARDEN").unwrap().text();
    assert!(p.contains("  statuses: To Do, In Progress, In Review, Done, closed\n") && p.contains("  owner: Ana Demo (1)\n"), "{p}");
}

#[test]
fn a_new_project() {
    let s = open(Server::new().config("kanboard"));
    let ctx = ctx();
    let new = |key: &str| NewProject { key: key.into(), title: "Orchard".into(), description: "Trees".into(), ..NewProject::default() };
    want(s.project_creator().unwrap().create(&ctx, &new("12")), Code::InvalidInput, "start it with a letter");
    assert_eq!(s.project_creator().unwrap().create(&ctx, &new("ORCHARD")).unwrap(), "ORCHARD");
    s.project_editor().unwrap().edit(&ctx, "ORCHARD", Some("Old orchard"), None).unwrap();
    s.status_editor().unwrap().add(&ctx, "ORCHARD", "Pruning").unwrap();
    s.status_editor().unwrap().rename(&ctx, "ORCHARD", "backlog", "Later").unwrap();
    want(s.status_editor().unwrap().rename(&ctx, "ORCHARD", "Closed", "x"), Code::InvalidInput, "no column");
    want(s.status_editor().unwrap().rename(&ctx, "ORCHARD", "Nowhere", "x"), Code::InvalidInput, "there is no column \"Nowhere\"");
    let p = s.projects().unwrap().project(&ctx, "ORCHARD").unwrap();
    assert_eq!((p.title.as_str(), p.description.as_str(), p.statuses.join(",").as_str()), ("Old orchard", "Trees", "Later,Done,Pruning,closed"));
    let loss = s.project_remover().unwrap().loss(&ctx, "GARDEN").unwrap();
    assert_eq!(loss.items.iter().map(|d| format!("{} {}", d.name, d.value)).collect::<Vec<_>>(), ["open tasks 2", "closed tasks 2"]);
    s.project_remover().unwrap().remove(&ctx, "ORCHARD").unwrap();
    want(s.projects().unwrap().project(&ctx, "ORCHARD"), Code::NotVisibleOrNotFound, "docket project list");
}

#[test]
fn people() {
    let s = open(Server::new().config("kanboard"));
    let f = s.finder().unwrap();
    let names = |text: &str| f.find(&ctx(), text).unwrap().people.into_iter().map(|p| p.id).collect::<Vec<_>>();
    assert_eq!((names("BEN"), names("demo"), names("emo")), (vec!["2".to_string(), "3".into()], vec!["1".to_string(), "2".into()], vec![]));
    assert_eq!(f.person(&ctx(), "2").unwrap().name, "Ben Demo");
    want(f.person(&ctx(), "4"), Code::NotVisibleOrNotFound, "no user with the number 4");
    assert_eq!(f.find(&ctx(), "zoe").unwrap().notes.len(), 1);
}

/// The fake works through a real port, for a program that needs an address.
#[test]
fn over_the_network() {
    let fake = Server::new();
    let server = http::serve(Arc::new(fake.clone()));
    let k = open(Config { address: server.url.clone(), transport: None, ..fake.config("kanboard") });
    assert_eq!(k.account(&ctx()).unwrap().name, "Ana Demo");
    assert_eq!(k.issue(&ctx(), "GARDEN-31").unwrap().fields.get("priority"), Some(&Value::text("2")));
}
