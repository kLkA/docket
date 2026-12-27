//! The module under the core.

use docket_base::http::{LoseAnswers, Wire};
use docket_base::{Answer, Code, Confirmer, Ctx, Plan, Result};
use docket_core::testing::{contract, Fixture};
use docket_core::{Client, Set, SharedService, Written};
use docket_linear::fake::{id, token, Server};
use docket_linear::{Config, Service};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

/// Every call to the API is a POST, so the body says what it is.
fn is_write(r: &Wire) -> bool {
    r.method != "POST" || r.json().get("query").text().starts_with("mutation ")
}

/// Counts the writes where they leave the module.
struct Count {
    inner: Arc<dyn docket_base::http::Transport>,
    writes: Arc<AtomicUsize>,
}

impl docket_base::http::Transport for Count {
    fn send(&self, ctx: &Ctx, r: &Wire) -> std::result::Result<docket_base::http::Response, docket_base::http::Failure> {
        self.writes.fetch_add(usize::from(is_write(r)), Ordering::SeqCst);
        self.inner.send(ctx, r)
    }
}

#[test]
fn the_contract() {
    contract(&|| {
        let s = Server::new();
        let writes = Arc::new(AtomicUsize::new(0));
        let net = LoseAnswers::new(Arc::new(Count { inner: s.config("linear").transport.unwrap(), writes: writes.clone() }), is_write);
        let open = |account: &str| -> SharedService { Arc::new(Service::new(Config { transport: Some(net.clone()), ..s.config(account) }).unwrap()) };
        let (other, drops) = (s.clone(), s.clone());
        Fixture {
            service: open("linear"),
            reader: open("linear-reader"),
            guest: open("linear-guest"),
            issue: "GARDEN-1",
            other: "GARDEN-2",
            missing: "GARDEN-99",
            project: "GARDEN",
            kind: "",
            creates: true,
            new_project: "ORCHARD",
            to: "In Review",
            move_set: Set::new(),
            relation: "blocks",
            back: "is blocked by",
            own_comment: "00000000-0000-4000-8000-000000000042",
            other_comment: "00000000-0000-4000-8000-000000000041",
            person: "00000000-0000-4000-8000-000000000002",
            several: "ben",
            query: r#"{"state": {"name": {"eq": "In Progress"}}}"#,
            writes: Box::new(move || writes.load(Ordering::SeqCst)),
            // A file needs a place, the upload and the attachment.
            more: vec![("attach", 2)],
            drop: Box::new(move || drops.drop_writes()),
            lose: Box::new(move || net.start()),
            change: Box::new(move |key, field, value| other.change(key, field, value)),
            secret: token("linear"),
        }
    });
}

struct Yes;

impl Confirmer for Yes {
    fn confirm(&self, _: &Ctx, _: &Plan) -> Result<Answer> {
        Ok(Answer { yes: true, reason: String::new() })
    }
}

fn client(s: &Server, account: &str) -> Client {
    let cfg = docket_core::Config { confirm: Some(Arc::new(Yes)), ..docket_core::Config::default() };
    Client::new(Arc::new(Service::new(s.config(account)).unwrap()), cfg).unwrap()
}

fn ctx() -> Ctx {
    Ctx::background()
}

#[track_caller]
fn apply(c: &Client, p: Result<Plan>) -> Written {
    let w = c.apply(&ctx(), &p.unwrap()).unwrap();
    assert!(w.different.is_empty() && w.note.is_empty(), "{}", w.text());
    w
}

#[track_caller]
fn want<T>(got: Result<T>, code: Code, text: &str) {
    let e = got.err().expect("a refusal");
    let r = e.refusal().expect("a refusal");
    assert!(r.code == code && r.text().contains(text), "got {}, want {code} with {text:?}", r.text());
}

fn set(pairs: &[(&str, &str)]) -> Set {
    pairs.iter().map(|(k, v)| (k.to_string(), vec![v.to_string()])).collect()
}

#[test]
fn show() {
    let text = client(&Server::new(), "linear").show(&ctx(), "GARDEN-1", true).unwrap().text();
    let end = format!(
        "  priority: High
  can move to \"Triage\" (\"Triage\", id {})
  can move to \"Todo\" (\"Todo\", id {})
  can move to \"In Review\" (\"In Review\", id {})
  can move to \"Done\" (\"Done\", id {})
  can move to \"Canceled\" (\"Canceled\", id {})

Water runs out at the tap.

--- Ben Demo, 2030-01-02T09:00:00Z, id {}
I saw it too.

--- Ana Demo, 2030-01-02T09:30:00Z, id {}
A new ring is on the way.
",
        id(50),
        id(51),
        id(53),
        id(54),
        id(55),
        id(41),
        id(42)
    );
    assert!(text.ends_with(&end), "{text}");
}

#[test]
fn an_edit() {
    let c = client(&Server::new(), "linear");
    let fields =
        set(&[("due_date", "2030-07-31"), ("priority", "urgent"), ("assignee", "@Ben Demo"), ("estimate", "3"), ("parent", "GARDEN-2"), ("linear_project", "spring planting"), ("description", "")]);
    let w = apply(&c, c.plan_edit(&ctx(), "GARDEN-1", &fields, &["leak".into()], &["needs docs".into()]));
    assert_eq!(w.issue.unwrap().value("priority").to_string(), "Urgent");
    let empty = set(&[("due_date", ""), ("priority", ""), ("assignee", ""), ("estimate", ""), ("parent", ""), ("linear_project", "")]);
    apply(&c, c.plan_edit(&ctx(), "GARDEN-1", &empty, &[], &[]));
    for (k, bad) in [("priority", "5"), ("estimate", "65")] {
        want(c.plan_edit(&ctx(), "GARDEN-1", &set(&[(k, bad)]), &[], &[]), Code::InvalidInput, "");
    }
}

#[test]
fn the_triage_needs_a_priority() {
    let s = Server::new();
    s.change("GARDEN-2", "status", "Triage");
    let c = client(&s, "linear");
    want(c.plan_move(&ctx(), "GARDEN-2", "Todo", &Set::new()), Code::InvalidInput, "priority");
    assert_eq!(apply(&c, c.plan_move(&ctx(), "GARDEN-2", "Todo", &set(&[("priority", "Low")]))).status, "Todo");
}

#[test]
fn links() {
    let s = Server::new();
    let c = client(&s, "linear");
    apply(&c, c.plan_link(&ctx(), "GARDEN-1", "is blocked by", "GARDEN-2"));
    let n = s.writes();
    let p = c.plan_link(&ctx(), "GARDEN-1", "is related to", "GARDEN-2").unwrap();
    want(c.apply(&ctx(), &p), Code::Conflict, "could replace it");
    want(c.plan_link(&ctx(), "GARDEN-1", "is a duplicate of", "GARDEN-2"), Code::InvalidInput, "has no link with the text");
    assert_eq!(s.writes(), n);
}

#[test]
fn rights() {
    let s = Server::new();
    let p = client(&s, "linear-unnamed").plan_comment(&ctx(), "GARDEN-1", "x").unwrap();
    assert!(p.text().contains("does not say if this account may do this"), "{}", p.text());
    s.change("GARDEN-1", "archivedAt", "2030-01-05T00:00:00Z");
    want(client(&s, "linear").plan_comment(&ctx(), "GARDEN-1", "x"), Code::MissingPermission, "an issue that is not in the archive");
    want(client(&s, "linear").custom_fields(&ctx(), ""), Code::ServiceRefused, "Linear has no custom fields");
}

#[test]
fn a_plan_does_not_show_the_token() {
    let c = client(&Server::new(), "linear");
    let file = std::env::temp_dir().join(format!("docket-linear-{}.txt", std::process::id()));
    std::fs::write(&file, "one").unwrap();
    let p = c.plan_attach(&ctx(), "GARDEN-1", file.to_str().unwrap());
    let shown = p.as_ref().map(|p| p.text()).unwrap();
    let w = apply(&c, p);
    std::fs::remove_file(&file).unwrap();
    let all = shown + &w.text() + &w.to_json().plain();
    assert!(!all.contains(&token("linear")) && !w.attachment_id.is_empty(), "{all}");
}
