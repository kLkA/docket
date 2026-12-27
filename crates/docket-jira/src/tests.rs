use crate::fake::{token, Server, ACCOUNTS, FIELDS, RULES, SITE};
use crate::{load_fields, parse_fields, reads, Config, Service};
use docket_base::http::{serve, Fake, LoseAnswers, Response, Transport, Wire};
use docket_base::json::{map, Value as Json};
use docket_base::{static_token, Answer, Can, Code, Ctx, Error, Ledger, MemoryLedger, Plan, PlanOptions, Refusal, Result};
use docket_core::testing::{contract, Fixture};
use docket_core::*;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

fn ctx() -> Ctx {
    Ctx::background()
}

fn rules(text: &str) -> Option<Arc<dyn Rules>> {
    Some(Arc::new(RulesFile::parse(text.as_bytes()).unwrap()))
}

fn with(at: Config, rules: Option<Arc<dyn Rules>>) -> Client {
    docket_core::testing::client(Arc::new(Service::new(at).unwrap()), rules)
}

fn client(s: &Server, account: &str, with_rules: bool) -> Client {
    with(s.config(account), if with_rules { rules(RULES) } else { None })
}

fn with_fields(s: &Server, text: &str) -> Client {
    with(Config { fields: parse_fields(text.as_bytes()).unwrap(), ..s.config("full") }, None)
}

fn want<T>(r: Result<T>, code: Code) -> Refusal {
    let e = r.err().unwrap_or_else(|| panic!("no refusal, want {code}"));
    let x = e.refusal().filter(|x| x.code == code).unwrap_or_else(|| panic!("got {e}, want {code}")).clone();
    assert!(!x.tried.is_empty() && !x.cause.is_empty() && !x.next.is_empty() && x.service == "jira", "a refusal has an empty part: {x:?}");
    assert!(!x.text().contains("demo-token-"), "a refusal shows the token: {}", x.text());
    x
}

fn set(pairs: &[(&str, &str)]) -> Set {
    let mut out = Set::new();
    for (k, v) in pairs {
        out.entry(k.to_string()).or_default().push(v.to_string());
    }
    out
}

fn texts(all: &[&str]) -> Vec<String> {
    all.iter().map(|s| s.to_string()).collect()
}

fn new(kind: &str, pairs: &[(&str, &str)], labels: &[&str]) -> NewIssue {
    NewIssue { project: "DEMO".into(), kind: kind.into(), set: set(pairs), labels: texts(labels) }
}

/// Applies a plan, and everything must be as planned.
fn done(c: &Client, p: Result<Plan>) -> Written {
    let w = c.apply(&ctx(), &p.unwrap()).unwrap();
    assert!(w.note.is_empty() && w.different.is_empty(), "{w:?}");
    w
}

/// Counts the writes where they leave the module.
struct Count(Arc<dyn Transport>, AtomicUsize);

impl Transport for Count {
    fn send(&self, ctx: &Ctx, r: &Wire) -> std::result::Result<Response, docket_base::http::Failure> {
        self.1.fetch_add(usize::from(!reads(&r.method, &r.path)), Ordering::SeqCst);
        self.0.send(ctx, r)
    }
}

#[test]
fn the_contract() {
    contract(&|| {
        let s = Server::new();
        let count = Arc::new(Count(Arc::new(Fake(Arc::new(s.clone()))), AtomicUsize::new(0)));
        let lose = LoseAnswers::new(count.clone(), |r| !reads(&r.method, &r.path));
        let of = |account: &str| -> SharedService { Arc::new(Service::new(Config { transport: Some(lose.clone()), ..s.config(account) }).unwrap()) };
        let dropped = s.clone();
        Fixture {
            service: of("full"),
            reader: of("reader"),
            guest: of("guest"),
            issue: "DEMO-1",
            other: "DEMO-2",
            missing: "DEMO-99",
            project: "DEMO",
            kind: "Task",
            creates: false,
            new_project: "LABS",
            to: "Review",
            move_set: Set::new(),
            relation: "blocks",
            back: "is blocked by",
            own_comment: "101",
            other_comment: "100",
            person: "acc-ben",
            several: "ben",
            query: "project = DEMO",
            writes: Box::new(move || count.1.load(Ordering::SeqCst)),
            more: vec![],
            drop: Box::new(move || dropped.drop_writes()),
            lose: Box::new(move || lose.start()),
            change: Box::new(move |key, field, value| s.change(key, if field == "title" { "summary" } else { field }, value)),
            secret: token("full"),
        }
    });
}

type Do = Box<dyn Fn(&Client) -> Result<()>>;

fn show(key: &'static str) -> Do {
    Box::new(move |c| c.show(&ctx(), key, true).map(drop))
}
fn planned(f: impl Fn(&Client) -> Result<Plan> + 'static) -> Do {
    Box::new(move |c| c.apply(&ctx(), &f(c)?).map(drop))
}
fn comment() -> Do {
    planned(|c| c.plan_comment(&ctx(), "DEMO-1", "hi"))
}
fn go(key: &'static str, to: &'static str) -> Do {
    planned(move |c| c.plan_move(&ctx(), key, to, &Set::new()))
}
fn value(k: &'static str, v: &'static str) -> Do {
    planned(move |c| c.plan_edit(&ctx(), "DEMO-1", &set(&[(k, v)]), &[], &[]))
}
fn search(jql: &'static str) -> Do {
    Box::new(move |c| c.search(&ctx(), jql, 0, &[]).map(drop))
}
fn create(kind: &'static str, pairs: &'static [(&str, &str)], labels: &'static [&str]) -> Do {
    planned(move |c| c.plan_create(&ctx(), &new(kind, pairs, labels)))
}
fn link(a: &'static str, relation: &'static str, b: &'static str) -> Do {
    planned(move |c| c.plan_link(&ctx(), a, relation, b))
}
fn edit_comment(id: &'static str, text: &'static str) -> Do {
    planned(move |c| c.plan_edit_comment(&ctx(), "DEMO-1", id, text))
}
fn assign(who: &'static str) -> Do {
    planned(move |c| c.plan_assign(&ctx(), "DEMO-1", who))
}
fn one(name: &'static str) -> Do {
    Box::new(move |c| c.one_person(&ctx(), name).map(drop))
}
fn history(key: &'static str) -> Do {
    Box::new(move |c| c.changelog(&ctx(), key, &[]).map(drop))
}

#[test]
fn each_cause() {
    use Code::*;
    const TITLE: &[(&str, &str)] = &[("title", "A new one")];
    let cases: Vec<(&str, &str, Do, Code, &str)> = vec![
        ("expired", "expired", show("DEMO-1"), TokenRejected, ""),
        ("failed login with 200", "silent", search("project = DEMO"), TokenRejected, ""),
        ("failed login, show", "silent", show("DEMO-1"), TokenRejected, ""),
        ("token without a scope", "scoped", comment(), MissingPermission, "write:jira-work"),
        ("no permission to comment", "reader", comment(), MissingPermission, "ADD_COMMENTS"),
        ("no permission to assign", "reader", value("assignee", "me"), MissingPermission, "EDIT_ISSUES,ASSIGN_ISSUES"),
        ("no permission to move", "reader", go("DEMO-1", "Review"), MissingPermission, "TRANSITION_ISSUES"),
        ("hidden issue", "guest", show("DEMO-1"), NotVisibleOrNotFound, ""),
        ("no such issue", "full", show("DEMO-99"), NotVisibleOrNotFound, ""),
        ("no such person", "full", value("assignee", "nobody"), NotVisibleOrNotFound, ""),
        ("rate limit", "busy", show("DEMO-1"), RateLimited, ""),
        ("down", "down", show("DEMO-1"), ServiceUnavailable, ""),
        ("wrong query", "full", search("nonsense"), InvalidInput, ""),
        ("wrong key", "full", show("../myself"), InvalidInput, ""),
        ("wrong date", "full", value("due_date", "tomorrow"), InvalidInput, ""),
        ("unknown field", "full", value("color", "red"), InvalidInput, ""),
        ("same value", "full", value("title", "The export has no header row"), Conflict, ""),
        ("no such move", "full", go("DEMO-1", "Done"), InvalidInput, ""),
        ("rule: move", "full", go("DEMO-2", "Done"), RuleViolation, ""),
        ("rule: empty field", "full", go("DEMO-1", "Review"), RuleViolation, ""),
        ("rule: label", "full", planned(|c| c.plan_edit(&ctx(), "DEMO-1", &Set::new(), &texts(&["urgent"]), &[])), RuleViolation, ""),
        ("rule: fixed field", "full", value("priority", "Low"), RuleViolation, ""),
        ("rule: needed label", "full", go("DEMO-2", "In Progress"), RuleViolation, ""),
        ("create: no permission", "reader", create("Task", TITLE, &[]), MissingPermission, "CREATE_ISSUES"),
        ("create: token without scope", "scoped", create("Task", TITLE, &[]), MissingPermission, "write:jira-work"),
        ("create: hidden project", "guest", create("Task", TITLE, &[]), NotVisibleOrNotFound, ""),
        ("create: no such type", "full", create("Story", TITLE, &[]), InvalidInput, ""),
        ("create: no type", "full", create(" ", TITLE, &[]), InvalidInput, ""),
        ("create: no summary", "full", create("Task", &[("title", " ")], &[]), InvalidInput, ""),
        ("create: needed field", "full", create("Bug", TITLE, &[]), InvalidInput, ""),
        ("create: sub-task, no parent", "full", create("Sub-task", TITLE, &[]), InvalidInput, ""),
        ("create: parent is no key", "full", create("Task", &[("title", "a"), ("parent", "x")], &[]), InvalidInput, ""),
        ("create: no such parent", "full", create("Task", &[("title", "a"), ("parent", "DEMO-99")], &[]), NotVisibleOrNotFound, ""),
        ("create: unknown field", "full", create("Task", &[("title", "a"), ("color", "red")], &[]), InvalidInput, ""),
        ("create: label with a space", "full", create("Task", TITLE, &["a b"]), InvalidInput, ""),
        ("create: rule, label", "full", create("Task", TITLE, &["urgent"]), RuleViolation, ""),
        ("create: rule, fixed field", "full", create("Task", &[("title", "a"), ("priority", "Low")], &[]), RuleViolation, ""),
        ("create: down", "down", create("Task", TITLE, &[]), ServiceUnavailable, ""),
        ("link: no permission", "reader", link("DEMO-1", "blocks", "DEMO-2"), MissingPermission, "LINK_ISSUES"),
        ("link: no such relation", "full", link("DEMO-1", "eats", "DEMO-2"), InvalidInput, ""),
        ("link: to itself", "full", link("DEMO-1", "blocks", "DEMO-1"), InvalidInput, ""),
        ("link: wrong key", "full", link("DEMO-1", "blocks", "2"), InvalidInput, ""),
        ("link: no such issue", "full", link("DEMO-1", "blocks", "DEMO-99"), NotVisibleOrNotFound, ""),
        ("edit comment: other author", "full", edit_comment("100", "x"), NoAccess, ""),
        ("edit comment: no permission", "reader", edit_comment("101", "x"), MissingPermission, "EDIT_OWN_COMMENTS"),
        ("edit comment: no such id", "full", edit_comment("999", "x"), NotVisibleOrNotFound, ""),
        ("edit comment: wrong id", "full", edit_comment("../1", "x"), InvalidInput, ""),
        ("edit comment: empty", "full", edit_comment("101", " "), InvalidInput, ""),
        ("edit comment: same text", "full", edit_comment("101", "The fix is on the way."), Conflict, ""),
        ("assign: no permission", "reader", assign("acc-ben"), MissingPermission, "ASSIGN_ISSUES"),
        ("assign: has it already", "full", assign("me"), Conflict, ""),
        ("assign: several people", "full", assign("@ben"), InvalidInput, ""),
        ("assign: nobody with the name", "full", assign("@zoe"), NotVisibleOrNotFound, ""),
        ("assign: no such account", "full", assign("zoe"), NotVisibleOrNotFound, ""),
        ("find: empty name", "full", one(" @"), InvalidInput, ""),
        ("find: several people", "full", one("ben"), InvalidInput, ""),
        ("find: not active", "full", one("ben old"), NotVisibleOrNotFound, ""),
        ("find: may not browse people", "guest", one("ana"), NotVisibleOrNotFound, ""),
        ("find: failed login", "silent", one("ana"), TokenRejected, ""),
        ("find: rate limit", "busy", one("ana"), RateLimited, ""),
        ("changelog: hidden issue", "guest", history("DEMO-1"), NotVisibleOrNotFound, ""),
        ("changelog: wrong key", "full", history("1"), InvalidInput, ""),
    ];
    for (name, account, run, code, missing) in cases {
        println!("{name}");
        let s = Server::new();
        let r = want(run(&client(&s, account, true)), code);
        assert_eq!((r.missing.join(","), s.writes()), (missing.into(), 0));
        assert!(code != RateLimited || r.retry_after_seconds == 12);
    }
}

#[test]
fn the_status_of_a_write() {
    use Code::*;
    let cases =
        [(400, InvalidInput), (403, NoAccess), (404, NotVisibleOrNotFound), (409, Conflict), (413, TooLarge), (422, ServiceRefused), (429, RateLimited), (500, OutcomeUnknown), (503, OutcomeUnknown)];
    for (status, code) in cases {
        let s = Server::new();
        let c = client(&s, "full", false);
        let p = c.plan_comment(&ctx(), "DEMO-1", "hi").unwrap();
        let n = c.plan_create(&ctx(), &new("Task", &[("title", "a")], &[])).unwrap();
        s.fail_writes(status);
        assert_eq!(want(c.apply(&ctx(), &p), code).http_status, status);
        let r = want(c.apply(&ctx(), &n), code);
        assert!(status < 500 || r.next.contains("search the project DEMO"), "{}", r.next);
    }
}

#[test]
fn no_token_and_no_network() {
    let at = |site: &str, t: &str| Config { site: site.into(), token: Some(static_token(t)), ..Config::default() };
    want(Service::new(Config { site: SITE.into(), ..Config::default() }), Code::TokenMissing);
    want(Service::new(at("http://example.com", "scratch-token")), Code::InvalidInput);
    let dead = serve(Arc::new(|_: &Wire| Response::status(200))).url.clone();
    std::thread::sleep(std::time::Duration::from_millis(100));
    for (t, code) in [("", Code::TokenMissing), ("scratch-token", Code::Network)] {
        want(with(at(&dead, t), None).show(&ctx(), "DEMO-1", false), code);
    }
}

/// The hidden prompt of the macOS command security cuts a token after 128 characters, and Jira only says that it is wrong.
#[test]
fn a_rejected_token_names_a_cut_value() {
    let only = |status: u16| Config { transport: Some(Arc::new(Fake(Arc::new(move |_: &Wire| Response::of(status, &map([])))))), ..Server::new().config("full") };
    for cfg in [only(401), only(200), Server::new().config("expired"), Server::new().config("silent")] {
        assert!(want(with(cfg, None).check(&ctx(), ""), Code::TokenRejected).next.contains("128 characters"));
    }
}

#[test]
fn a_check_names_every_action() {
    let r = client(&Server::new(), "reader", false).check(&ctx(), "DEMO").unwrap();
    let got: Vec<_> = r.abilities.iter().map(|a| format!("{}={}", a.name, a.can.name())).collect();
    assert_eq!(got.join(" "), "show=yes search=yes changelog=yes create=no comment=no edit-comment=no set=no assign=no move=no link=no attach=no edit-project=no create-project=no delete-project=no edit-fields=no find-person=unknown edit-statuses=no");
    let r = client(&Server::new(), "full", false).check(&ctx(), "").unwrap();
    assert!(r.abilities.iter().any(|a| a.name == "set" && a.can == Can::Partly) && r.abilities.iter().any(|a| a.name == "edit-fields" && a.can == Can::Yes));
}

#[test]
fn the_whole_way() {
    let s = Server::new();
    let c = client(&s, "full", true);
    done(&c, c.plan_edit(&ctx(), "DEMO-1", &set(&[("reviewer", "acc-ben"), ("due_date", "2030-02-01"), ("assignee", "")]), &texts(&["needs-docs"]), &texts(&["area-export"])));
    done(&c, c.plan_edit(&ctx(), "DEMO-1", &set(&[("assignee", "me")]), &[], &[]));
    done(&c, c.plan_comment(&ctx(), "DEMO-1", "Ready for a look."));
    assert_eq!(done(&c, c.plan_move(&ctx(), "DEMO-1", "review", &Set::new())).status, "Review");
    let i = c.show(&ctx(), "DEMO-1", true).unwrap();
    assert_eq!((i.fields["reviewer"].to_string(), i.fields["due_date"].to_string(), i.labels.join(" ")), ("Ben Demo (acc-ben)".into(), "2030-02-01".into(), "needs-docs".into()));
    assert_eq!((i.fields["assignee"].0[0].text.as_str(), i.comments.len(), i.comments[2].body.as_str()), ("Ana Demo", 3, "Ready for a look."));
}

/// A plan is old only when a value changed that it sets, or that a rule of the move reads.
#[test]
fn what_makes_a_plan_old() {
    type Make = fn(&Client) -> Result<Plan>;
    let go: Make = |c| c.plan_move(&ctx(), "DEMO-1", "Review", &Set::new());
    let start: Make = |c| c.plan_move(&ctx(), "DEMO-2", "In Progress", &Set::new());
    let title: Make = |c| c.plan_edit(&ctx(), "DEMO-1", &set(&[("title", "New"), ("due_date", "2030-02-01")]), &[], &[]);
    let labels: Make = |c| c.plan_edit(&ctx(), "DEMO-1", &Set::new(), &texts(&["needs-docs"]), &[]);
    let comment: Make = |c| c.plan_comment(&ctx(), "DEMO-1", "hi");
    let edit: Make = |c| c.plan_edit_comment(&ctx(), "DEMO-1", "101", "Done.");
    let assign: Make = |c| c.plan_assign(&ctx(), "DEMO-1", "acc-ben");
    let link: Make = |c| c.plan_link(&ctx(), "DEMO-1", "blocks", "DEMO-2");
    let child: Make = |c| c.plan_create(&ctx(), &new("Sub-task", &[("title", "a"), ("parent", "DEMO-2")], &[]));
    // An empty cause: the plan still works.
    for (plan, key, field, value, cause) in [
        (go, "DEMO-1", "new comment", "I have a question", ""),
        (go, "DEMO-1", "priority", "Low", ""),
        (go, "DEMO-1", "label", "other", ""),
        (go, "DEMO-1", "status", "To Do", "status was"),
        (go, "DEMO-1", "customfield_10010", "acc-ana", "reviewer was"),
        (start, "DEMO-2", "label", "area-b", "label for area-* was"),
        (start, "DEMO-2", "label", "other", ""),
        (title, "DEMO-1", "new comment", "x", ""),
        (title, "DEMO-1", "priority", "Low", ""),
        (title, "DEMO-1", "summary", "Other", "title was"),
        (title, "DEMO-1", "status", "Review", "status was"),
        (labels, "DEMO-1", "label", "x", "labels was"),
        (comment, "DEMO-1", "new comment", "x", ""),
        (comment, "DEMO-1", "status", "Done", "status was"),
        (edit, "DEMO-1", "new comment", "x", ""),
        (edit, "DEMO-1", "comment", "Changed in the browser", "text of the comment was"),
        (assign, "DEMO-1", "new comment", "x", ""),
        (assign, "DEMO-1", "assignee", "", "assignee was"),
        (link, "DEMO-2", "new comment", "x", ""),
        (link, "DEMO-2", "status", "Done", "the status of DEMO-2 was"),
        (link, "DEMO-2", "summary", "Renamed", ""),
        (child, "DEMO-2", "summary", "Renamed", ""),
        (child, "DEMO-2", "status", "Done", "the status of DEMO-2 was"),
        (child, "DEMO-2", "new comment", "x", ""),
    ] {
        println!("{field} {value} {cause}");
        let s = Server::new();
        s.change("DEMO-1", "customfield_10010", "acc-ben");
        s.change("DEMO-2", "label", "area-a");
        let c = client(&s, "full", true);
        let p = plan(&c).unwrap();
        if field == "new comment" {
            s.add_comment(key, value);
        } else {
            s.change(key, field, value);
        }
        let out = c.apply(&ctx(), &p);
        if cause.is_empty() {
            out.unwrap();
        } else {
            let r = want(out, Code::TargetChanged);
            assert!(r.cause.contains(cause) && s.writes() == 0, "{}", r.cause);
        }
    }
}

/// A plan runs only with the rules that it was made with. "none" is a client without rules.
#[test]
fn the_plan_and_the_write_use_the_same_rules() {
    let (s, ledger): (_, Arc<dyn Ledger>) = (Server::new(), Arc::new(MemoryLedger::default()));
    let open = |text: &str| {
        let yes = |_: &Ctx, _: &Plan| -> Result<Answer> { Ok(Answer::yes()) };
        let cfg = docket_core::Config { rules: if text == "none" { None } else { rules(text) }, confirm: Some(Arc::new(yes)), ledger: Some(ledger.clone()), ..Default::default() };
        Client::new(Arc::new(Service::new(s.config("full")).unwrap()), cfg).unwrap()
    };
    const STRICT: &str = "projects: {DEMO: {fixed: [priority], labels: ['area-*']}}";
    for (made, applied) in [("none", STRICT), (STRICT, "none"), ("", STRICT), (STRICT, "projects: {DEMO: {fixed: [priority]}}")] {
        let p = open(made).plan_comment(&ctx(), "DEMO-1", "hi").unwrap();
        assert_eq!(p.text().contains("there are no rules"), made == "none");
        let before = s.writes();
        assert!(want(open(applied).apply(&ctx(), &p), Code::PlanUnusable).cause.contains("rules"));
        assert_eq!(s.writes(), before);
        // The same rules with a comment and another order.
        let again = made.replace(STRICT, "# a comment\nprojects: {DEMO: {labels: ['area-*'], fixed: [priority]}}");
        open(&again).apply(&ctx(), &p).unwrap();
    }
}

/// Changes the issue after the last check of the plan and before the write.
#[test]
fn the_write_is_the_one_of_the_plan() {
    let s = Server::new();
    let left = Arc::new(AtomicUsize::new(100));
    let (inner, count) = (s.clone(), left.clone());
    let late = move |r: &Wire| {
        use docket_base::http::Handler;
        if r.method == "GET" && r.path.ends_with("/issue/DEMO-1") && count.fetch_sub(1, Ordering::SeqCst) == 1 {
            inner.change("DEMO-1", "summary", "Changed at the last moment");
        }
        inner.handle(r)
    };
    let c = with(Config { transport: Some(Arc::new(Fake(Arc::new(late)))), ..s.config("full") }, None);
    let p = c.plan_edit(&ctx(), "DEMO-1", &set(&[("title", "New")]), &[], &[]).unwrap();
    // The check before the question, the check after it, and the read for the write.
    left.store(3, Ordering::SeqCst);
    let r = want(c.apply(&ctx(), &p), Code::TargetChanged);
    assert!(r.cause.contains("than the plan shows") && s.writes() == 0, "{}", r.cause);
}

#[test]
fn a_search_has_pages_and_says_what_it_cannot_see() {
    let r = client(&Server::new(), "full", false).search(&ctx(), "project = DEMO", 1, &[]).unwrap();
    assert!(r.issues.len() == 1 && r.more);
    let r = client(&Server::new(), "guest", false).search(&ctx(), "project = DEMO", 0, &[]).unwrap();
    assert!(r.issues.is_empty() && r.notes.len() == 1);
}

#[test]
fn the_file_with_the_fields() {
    for text in [
        "a: {id: customfield_1, type: text, kind: x}",
        "a: {id: customfield_1, type: thing}",
        "a: {type: text}",
        "prio: {id: priority, type: option}",
        "tags: {id: labels, type: text}",
        "{a: {id: customfield_1, type: text}, b: {id: customfield_1, type: text}}",
        "title: {id: customfield_1, type: text}",
        "status: {id: customfield_1, type: text}",
        "{}\n---\n{}",
        "a: [",
        "[a]",
    ] {
        want(parse_fields(text.as_bytes()), Code::InvalidInput);
    }
    assert!(parse_fields(b"").unwrap().is_empty());
    let file = folder().join("fields.yaml");
    std::fs::write(&file, FIELDS).unwrap();
    assert_eq!(load_fields(&file.to_string_lossy()).unwrap().len(), 2);
    want(load_fields("/no/such/file"), Code::InvalidInput);
}

/// A typing error in the key of a project must not switch its rules off without a word.
#[test]
fn a_project_that_the_rules_do_not_name() {
    let c = with(Server::new().config("full"), rules("projects: {DMO: {fixed: [priority]}}"));
    for p in [
        c.plan_comment(&ctx(), "DEMO-1", "hi"),
        c.plan_edit(&ctx(), "DEMO-1", &set(&[("priority", "Low")]), &[], &[]),
        c.plan_create(&ctx(), &new("Task", &[("title", "a")], &[])),
        c.plan_link(&ctx(), "DEMO-1", "blocks", "DEMO-2"),
    ] {
        let r = want(p, Code::RuleViolation);
        assert!(r.cause.contains("does not name the project DEMO") && r.next.contains("DEMO: {}"), "{}", r.text());
    }
    c.show(&ctx(), "DEMO-1", false).unwrap();
    for (text, warnings) in [("projects: {DEMO: {}}", 0), ("", 1)] {
        assert_eq!(with(Server::new().config("full"), rules(text)).plan_comment(&ctx(), "DEMO-1", "hi").unwrap().warnings.len(), warnings);
    }
}

#[test]
fn an_issue_that_moved_to_another_project() {
    type Make = fn(&Client) -> Result<Plan>;
    let comment: Make = |c| c.plan_comment(&ctx(), "DEMO-1", "hi");
    let link: Make = |c| c.plan_link(&ctx(), "DEMO-1", "blocks", "DEMO-2");
    for (plan, key) in [(comment, "DEMO-1"), (link, "DEMO-2")] {
        let s = Server::new();
        let c = client(&s, "full", true);
        let p = plan(&c).unwrap();
        s.move_issue(key, "FREE-7");
        let r = want(c.apply(&ctx(), &p), Code::TargetChanged);
        assert!(r.cause.contains("FREE-7") && s.writes() == 0, "{}", r.cause);
        want(plan(&c), Code::RuleViolation);
    }
}

/// The text of a large field comes in two forms. No form may look like an empty field.
#[test]
fn a_large_text_is_never_empty() {
    let c = with_fields(&Server::new(), "steps: {id: customfield_10012, type: text}");
    let shown = c.show(&ctx(), "DEMO-1", false).unwrap().fields["steps"].to_string();
    assert_eq!(shown, "Export a list.\nOpen the file.");
    assert_eq!(c.search(&ctx(), "project = DEMO", 0, &[]).unwrap().issues[0].fields["steps"].to_string(), shown);
    // The file has a wrong type, so the value cannot be read. It is still there.
    for kind in ["number", "option", "person", "text, many: true"] {
        let c = with_fields(&Server::new(), &format!("steps: {{id: customfield_10012, type: {kind}}}"));
        assert!(c.show(&ctx(), "DEMO-1", false).unwrap().fields["steps"].to_string().contains("cannot be read"), "{kind}");
    }
}

/// Everybody can compute a valid hash, so a plan can show one thing and hold another one.
#[test]
fn a_plan_that_shows_something_else() {
    let s = Server::new();
    let c = client(&s, "full", false);
    let folder = folder();
    let (a, b) = (folder.join("a.txt"), folder.join("b.txt"));
    std::fs::write(&a, "one").unwrap();
    std::fs::write(&b, "one").unwrap();
    let comment = c.plan_comment(&ctx(), "DEMO-1", "Fine").unwrap();
    let attachment = c.plan_attach(&ctx(), "DEMO-1", &a.to_string_lossy()).unwrap();
    let create = c.plan_create(&ctx(), &new("Task", &[("title", "a")], &[])).unwrap();
    // It names a status and holds the transition to another one.
    let mut other_move = c.plan_move(&ctx(), "DEMO-1", "Review", &Set::new()).unwrap();
    other_move.basis.insert("target of the move".into(), "To Do".into());
    // With the same status only the name of the issue tells the two apart.
    s.change("DEMO-2", "status", "In Progress");
    let quiet = Plan { warnings: vec![], ..comment.clone() };
    let text = |k: &str, t: &str| map([("key", k.into()), ("comment", t.into())]);
    for (p, payload) in [
        (&comment, text("DEMO-1", "Not fine")),
        (&comment, text("DEMO-2", "Fine")),
        (&quiet, text("DEMO-1", "Fine")),
        (&attachment, map([("key", "DEMO-1".into()), ("file", b.to_string_lossy().into_owned().into())])),
        (&create, map([("project", "DEMO".into()), ("kind", "1".into()), ("set", map([("title", Json::Array(vec!["b".into()]))]))])),
        (&other_move, map([("key", "DEMO-1".into()), ("move_id", "41".into())])),
    ] {
        let forged = p.clone().seal(&PlanOptions::default(), &payload).unwrap();
        assert!(c.apply(&ctx(), &forged).is_err() && s.writes() == 0, "a forged plan ran: {}", payload.plain());
    }
    c.apply(&ctx(), &comment).unwrap();
}

/// Somebody can change the workflow after the plan.
#[test]
fn a_transition_that_leads_elsewhere() {
    for to in ["Done", ""] {
        let s = Server::new();
        let c = client(&s, "full", false);
        let p = c.plan_move(&ctx(), "DEMO-1", "Review", &Set::new()).unwrap();
        s.change_transition("31", to);
        let r = want(c.apply(&ctx(), &p), Code::TargetChanged);
        assert!(r.cause.contains(r#"target of the move was "Review""#) && s.writes() == 0, "{}", r.cause);
    }
}

fn folder() -> PathBuf {
    let dir = docket_base::files::real(&std::env::temp_dir()).unwrap().join(format!("docket-test-{}", docket_base::hash::random_text()));
    docket_base::files::make_folder(&dir).unwrap();
    dir
}

#[test]
fn an_attachment() {
    let s = Server::new();
    let c = client(&s, "full", true);
    let path = folder().join(r#"the "list".csv"#);
    std::fs::write(&path, "a,b\n1,2\n").unwrap();
    let full = path.to_string_lossy();
    let p = c.plan_attach(&ctx(), "DEMO-1", &full).unwrap();
    const SUM: &str = "492d5ea496056f1a6a6592241032fab764c321596317930b4fa0e1e8bc3b7470";
    assert_eq!(p.changes.iter().map(|c| c.to.as_str()).collect::<Vec<_>>(), [r#"the "list".csv"#, &full, "8", SUM]);
    assert_eq!(p.basis["content of the file"], SUM);
    // Another content makes the plan old, and with the first one it works again. A new comment does not matter.
    std::fs::write(&path, "a,b\n1,3\n").unwrap();
    assert!(want(c.apply(&ctx(), &p), Code::TargetChanged).cause.contains("content of the file was"));
    std::fs::write(&path, "a,b\n1,2\n").unwrap();
    s.add_comment("DEMO-1", "x");
    let w = done(&c, Ok(p.clone()));
    assert!(!w.attachment_id.is_empty() && w.action == "add_attachment");
    assert_eq!(s.attachments("DEMO-1"), BTreeMap::from([(r#"the "list".csv"#.into(), "a,b\n1,2\n".into())]));
    want(c.apply(&ctx(), &p), Code::AlreadyApplied);
}

/// The person who confirms sees where the write goes and as whom, and the whole text of it.
#[test]
fn a_plan_names_its_profile_and_its_site() {
    let c = Client::new(Arc::new(Service::new(Server::new().config("full")).unwrap()), docket_core::Config { profile: "work".into(), ..Default::default() }).unwrap();
    let long = "roses ".repeat(5000) + "end";
    let text = c.plan_comment(&ctx(), "DEMO-1", &long).unwrap().text();
    for part in [&format!("  as:          Ana Demo (user acc-ana) at {SITE}\n"), "  target:      DEMO-1: ", "(profile work)\n", &long] {
        assert!(text.contains(part), "no {part:.80} in {text:.600}");
    }
}

/// The core refuses such a name. The module keeps it inside the header also for another caller.
#[test]
fn a_line_break_in_the_name_of_a_file() {
    let s = Server::new();
    let j = Service::new(s.config("full")).unwrap();
    Attacher::attach(&j, &ctx(), "DEMO-1", "a\r\nX-Own: \"1\"\r\n\r\nb.txt", b"one").unwrap();
    assert_eq!(s.attachments("DEMO-1"), BTreeMap::from([("a%0D%0AX-Own: \"1\"%0D%0A%0D%0Ab.txt".into(), "one".into())]));
}

/// A link must not show a harmless name for another file.
#[test]
fn an_attachment_behind_a_link() {
    let s = Server::new();
    let c = client(&s, "full", true);
    let dir = folder();
    let (secret, report, other) = (dir.join("secret.txt"), dir.join("report.csv"), dir.join("other.txt"));
    std::fs::write(&secret, "key").unwrap();
    std::os::unix::fs::symlink(&secret, &report).unwrap();
    let p = c.plan_attach(&ctx(), "DEMO-1", &report.to_string_lossy()).unwrap();
    assert!(!p.text().contains("report.csv") && Path::new(&p.changes[1].to) == secret, "{}", p.text());
    // The file becomes a link to the same content after the plan.
    std::fs::rename(&secret, &other).unwrap();
    std::os::unix::fs::symlink(&other, &secret).unwrap();
    assert!(want(c.apply(&ctx(), &p), Code::PlanUnusable).cause.contains("is a link to") && s.writes() == 0);
}

#[test]
fn an_attachment_is_refused() {
    let dir = folder();
    let file = |name: &str, data: Vec<u8>| {
        std::fs::write(dir.join(name), data).unwrap();
        dir.join(name).to_string_lossy().into_owned()
    };
    let small = file("a.txt", b"one".to_vec());
    let big = file("big", vec![b'x'; MAX_ATTACHMENT as usize + 1]);
    let hidden = file("a\u{202e}txt.exe", b"x".to_vec());
    let here = dir.to_string_lossy().into_owned();
    // A line break could add a header of its own to the form.
    for name in ["a\nb.txt", "a\rb.txt", "a\tb.txt", "a\u{85}b.txt", "a\x1bb.txt"] {
        let s = Server::new();
        let r = want(client(&s, "full", true).plan_attach(&ctx(), "DEMO-1", &file(name, b"x".to_vec())), Code::InvalidInput);
        assert!(r.cause.contains("a line break or another control character") && s.writes() == 0, "{name:?}: {}", r.cause);
    }
    for (account, key, path, limit, code) in [
        ("reader", "DEMO-1", &small, 0, Code::MissingPermission),
        ("guest", "DEMO-1", &small, 0, Code::NotVisibleOrNotFound),
        ("full", "1", &small, 0, Code::InvalidInput),
        ("full", "DEMO-1", &format!("{small}x"), 0, Code::InvalidInput),
        ("full", "DEMO-1", &here, 0, Code::InvalidInput),
        ("full", "DEMO-1", &hidden, 0, Code::InvalidInput),
        ("full", "DEMO-1", &big, 0, Code::TooLarge),
        ("full", "DEMO-1", &small, 2, Code::TooLarge),
        ("full", "DEMO-1", &small, -1, Code::ServiceRefused),
    ] {
        let s = Server::new();
        if limit != 0 {
            s.limit_uploads(limit);
        }
        want(client(&s, account, true).plan_attach(&ctx(), key, path), code);
    }
}

#[test]
fn a_new_issue() {
    let s = Server::new();
    let c = client(&s, "full", true);
    let pairs = [("title", "Write the header"), ("description", "One line.\nWith names."), ("assignee", "@Benita"), ("reviewer", "me"), ("parent", "DEMO-1"), ("due_date", "")];
    let p = c.plan_create(&ctx(), &new("sub-TASK", &pairs, &["needs-docs", "area-a", "area-a"])).unwrap();
    let text = p.text();
    for part in [
        "a new issue in DEMO",
        r#"type: (empty) -> "Sub-task""#,
        "Benita Sample (acc-benita)",
        "under DEMO-1: The export has no header row",
        r#"parent: (empty) -> "DEMO-1""#,
        "+ With names.",
        "area-a, needs-docs",
    ] {
        assert!(text.contains(part), "{part}\n{text}");
    }
    let w = done(&c, Ok(p));
    assert!(w.key == "DEMO-3" && w.status == "To Do" && w.link.ends_with("/browse/DEMO-3") && s.writes() == 1);
    let i = c.show(&ctx(), "DEMO-3", false).unwrap();
    assert_eq!(
        (i.kind.as_str(), i.fields["parent"].to_string(), i.fields["reviewer"].to_string(), i.labels.join(" ")),
        ("Sub-task", "DEMO-1".into(), "Ana Demo (acc-ana)".into(), "area-a needs-docs".into())
    );
    // Only a Bug needs a priority. The type is given by its id.
    assert!(want(c.plan_create(&ctx(), &new("2", &[("title", "a")], &[])), Code::InvalidInput).cause.ends_with("in: Priority (priority)"));
    client(&s, "full", false).plan_create(&ctx(), &new("2", &[("title", "a"), ("priority", "High")], &[])).unwrap();
}

#[test]
fn a_link() {
    for (relation, back) in [("blocks", "is blocked by"), ("Is Blocked By", "blocks"), ("relates to", "relates to")] {
        let s = Server::new();
        let c = client(&s, "full", true);
        let p = c.plan_link(&ctx(), "DEMO-1", relation, "DEMO-2").unwrap();
        assert!(p.text().contains(&format!("DEMO-1 {} DEMO-2", relation.to_lowercase())) && p.text().contains("DEMO-2: Add a dark theme"));
        done(&c, Ok(p));
        let i = c.show(&ctx(), "DEMO-2", false).unwrap();
        assert_eq!(i.links, [Link { relation: back.into(), key: "DEMO-1".into(), title: "The export has no header row".into(), status: "In Progress".into() }]);
        assert!(want(c.plan_link(&ctx(), "DEMO-1", relation, "DEMO-2"), Code::Conflict).cause.contains("already"));
    }
    // The direction is checked after the write, because the documentation does not say it clearly.
    let s = Server::new();
    s.reverse_links();
    let c = client(&s, "full", false);
    let w = c.apply(&ctx(), &c.plan_link(&ctx(), "DEMO-1", "blocks", "DEMO-2").unwrap()).unwrap();
    assert!(w.different.len() == 1 && w.text().contains(r#"link to DEMO-2 is "is blocked by" and not "blocks""#), "{}", w.text());
    let s = Server::new();
    let c = client(&s, "full", false);
    let p = c.plan_link(&ctx(), "DEMO-1", "blocks", "DEMO-2").unwrap();
    s.fail_writes(404);
    assert!(want(c.apply(&ctx(), &p), Code::NotVisibleOrNotFound).cause.contains("several meanings"));
}

#[test]
fn a_comment_keeps_who_may_see_it() {
    let s = Server::new();
    let c = client(&s, "full", true);
    for text in ["The fix is ready.", "The fix is released."] {
        let p = c.plan_edit_comment(&ctx(), "DEMO-1", "101", text).unwrap();
        // The second round shows that the first write kept it.
        assert!(p.warnings.len() == 1 && p.warnings[0].contains(r#"role "Developers""#), "{}", p.text());
        let w = done(&c, Ok(p));
        assert!(w.comment_id == "101" && w.link.ends_with("focusedCommentId=101"));
    }
}

#[test]
fn all_pages_of_the_comments() {
    let s = Server::new();
    let c = client(&s, "full", false);
    for n in 0..5 {
        s.add_comment("DEMO-1", &format!("more {n}"));
    }
    let i = c.show(&ctx(), "DEMO-1", true).unwrap();
    assert!(i.comments.len() == 7 && i.comments[0].id == "100" && i.comments[6].body == "more 4" && !i.more_comments);
    for n in 0..1000 {
        s.add_comment("DEMO-1", &format!("many {n}"));
    }
    let i = c.show(&ctx(), "DEMO-1", true).unwrap();
    assert!(i.comments.len() == 1000 && i.comments[0].body == "many 0" && i.comments[999].body == "many 999" && i.more_comments);
}

#[test]
fn people() {
    let s = Server::new();
    let c = client(&s, "full", true);
    for (who, id) in [("@Ben Demo", "acc-ben"), ("me", "acc-ana"), ("acc-ben", "acc-ben"), ("", "")] {
        done(&c, c.plan_assign(&ctx(), "DEMO-1", who));
        assert_eq!(c.show(&ctx(), "DEMO-1", false).unwrap().fields["assignee"].0.first().map_or("", |i| &i.id), id);
    }
    for (name, ids) in [("ben", "acc-ben acc-benita"), (" @Benita ", "acc-benita"), ("Ben@demo.example", "acc-ben"), ("zoe", "")] {
        let r = c.find_people(&ctx(), name).unwrap();
        assert_eq!(r.people.iter().map(|p| p.id.as_str()).collect::<Vec<_>>().join(" "), ids);
        assert_eq!(r.people.len() == 1, r.notes.is_empty());
    }
    assert!(want(c.one_person(&ctx(), "ben"), Code::InvalidInput).cause.contains("Ben Demo (acc-ben), Benita Sample (acc-benita)"));
}

/// A service that gives one answer to everything but the question for the account.
fn answer(body: &'static str) -> Config {
    let give = move |r: &Wire| {
        let me = br#"{"accountId": "acc-ana", "displayName": "Ana Demo"}"#;
        Response { status: 200, body: if r.path.ends_with("/myself") { me.to_vec() } else { body.into() }, ..Response::default() }
    };
    Config { site: SITE.into(), token: Some(static_token("scratch-token")), transport: Some(Arc::new(Fake(Arc::new(give)))), ..Config::default() }
}

#[test]
fn only_a_whole_name_decides() {
    let cases: [(&str, &[(&str, &str)]); 3] = [
        (r#"[{"accountId": "1", "displayName": "Ann Lee"}, {"accountId": "2", "displayName": "Ann Leeson"}]"#, &[("ann lee", "1"), ("@Ann  Lee", "1"), ("ann", ""), ("ann le", "")]),
        (r#"[{"accountId": "1", "displayName": "Ann"}, {"accountId": "2", "displayName": "Ann Lee"}]"#, &[("ann", "")]),
        (r#"[{"accountId": "1", "displayName": "Ann Lee"}, {"accountId": "2", "displayName": "Ann Lee"}]"#, &[("ann lee", "")]),
    ];
    for (list, names) in cases {
        let c = with(answer(list), None);
        for (name, id) in names {
            match c.one_person(&ctx(), name) {
                Ok(p) => assert_eq!(p.id, *id, "{name}"),
                e => assert!(id.is_empty() && want(e, Code::InvalidInput).cause.contains("match"), "{name}"),
            }
        }
    }
}

#[test]
fn the_changelog() {
    let s = Server::new();
    let c = client(&s, "full", true);
    done(&c, c.plan_move(&ctx(), "DEMO-1", "To Do", &Set::new()));
    for (fields, ids) in [("", "9001 9002 9003 9100"), ("status", "9003 9100"), ("Status", "9003 9100"), ("assignee", "9002"), ("priority,assignee", "9001 9002"), ("due_date", "")] {
        let fields: Vec<String> = fields.split(',').filter(|f| !f.is_empty()).map(Into::into).collect();
        let l = c.changelog(&ctx(), "DEMO-1", &fields).unwrap();
        assert_eq!((l.entries.iter().map(|e| e.id.as_str()).collect::<Vec<_>>().join(" "), l.more), (ids.into(), false));
    }
    s.add_history("DEMO-1", "duedate", "", "2030-02-01");
    let l = c.changelog(&ctx(), "DEMO-1", &texts(&["due_date"])).unwrap();
    assert!(l.entries.len() == 1 && l.entries[0].service_field == "duedate");
}

#[test]
fn a_move_that_needs_a_resolution() {
    let s = Server::new();
    s.change("DEMO-1", "status", "Review");
    let c = client(&s, "full", false);
    let i = c.show(&ctx(), "DEMO-1", false).unwrap();
    assert!(i.text().contains(r#"can move to "Done" ("Accept", id 51), needs Resolution (resolution)"#) && i.moves[0].done, "{}", i.text());
    assert!(want(c.plan_move(&ctx(), "DEMO-1", "Done", &Set::new()), Code::InvalidInput).cause.contains("resolution (Resolution (resolution))"));
    let r = want(c.plan_move(&ctx(), "DEMO-1", "Done", &set(&[("resolution", "Fixed"), ("due_date", "2030-01-01")])), Code::InvalidInput);
    assert!(r.next.contains("this move takes: fix_versions, resolution"));
    let w = done(&c, c.plan_move(&ctx(), "DEMO-1", "Done", &set(&[("resolution", "Fixed"), ("fix_versions", "1.4"), ("fix_versions", "1.3")])));
    let i = w.issue.unwrap();
    assert_eq!((w.status.as_str(), i.fields["resolution"].to_string(), i.fields["fix_versions"].to_string()), ("Done", "Fixed".into(), "1.4, 1.3".into()));
}

#[test]
fn values_of_fields() {
    let s = Server::new();
    let c = client(&s, "full", false);
    let all = [("components", "Export"), ("components", "Files, old"), ("testers", "@Ben Demo"), ("testers", "acc-benita"), ("affects_versions", "1.3"), ("environment", "Demo OS 5")];
    let i = done(&c, c.plan_edit(&ctx(), "DEMO-1", &set(&all), &[], &[])).issue.unwrap();
    assert_eq!((i.fields["components"].to_string(), i.fields["testers"].to_string()), ("Export, Files, old".into(), "Ben Demo (acc-ben), Benita Sample (acc-benita)".into()));
    let i = done(&c, c.plan_edit(&ctx(), "DEMO-1", &set(&[("components", ""), ("testers", "")]), &[], &[])).issue.unwrap();
    assert!(i.fields["components"].is_empty() && i.fields["testers"].is_empty() && i.fields["environment"].to_string() == "Demo OS 5");
    // A number keeps its value.
    let points = "points: {id: customfield_10020, type: number}";
    let c = with_fields(&s, points);
    let p = c.plan_edit(&ctx(), "DEMO-1", &set(&[("points", "3.0")]), &[], &[]).unwrap();
    assert_eq!(p.changes[0].to, "3");
    // Another id behind a name would write to another field.
    assert!(want(with_fields(&s, &points.replace("20,", "21,")).apply(&ctx(), &p), Code::PlanUnusable).cause.contains("the settings"));
    assert_eq!(done(&c, Ok(p)).issue.unwrap().fields["points"].to_string(), "3");
    for bad in ["many", "NaN", "Inf"] {
        want(c.plan_edit(&ctx(), "DEMO-1", &set(&[("points", bad)]), &[], &[]), Code::InvalidInput);
    }
}

#[test]
fn projects() {
    let c = client(&Server::new(), "full", true);
    assert_eq!(c.projects(&ctx()).unwrap().text(), "DEMO  [admin]  Demo project\nLAB  [write]  Laboratory\nOLD  [read]  Old project\n");
    assert_eq!(
        c.project(&ctx(), "DEMO").unwrap().text(),
        "DEMO: Demo project\nhttps://demo.example/browse/DEMO\n  this account may: admin\n  owner: Ben Demo (acc-ben)\n  type: software, managed by the company\n  issue types: Bug, Sub-task, Task\n  statuses: Done, In Progress, Review, To Do\n\nEverything for the demo.\n"
    );
}

#[test]
fn read_only() {
    let s = Server::new();
    let count = Arc::new(Count(Arc::new(Fake(Arc::new(s.clone()))), AtomicUsize::new(0)));
    let j = Service::new(Config { transport: Some(count.clone()), read_only: true, ..s.config("full") }).unwrap();
    let title = Fields::from([("title".into(), Value::text("x"))]);
    let writes: Vec<Result<()>> = vec![
        Commenter::add(&j, &ctx(), "DEMO-1", "x").map(drop),
        Commenter::edit(&j, &ctx(), "DEMO-1", "101", "x"),
        Editor::edit(&j, &ctx(), "DEMO-1", &title, &[], &[]),
        Editor::edit(&j, &ctx(), "DEMO-1", &Fields::from([("assignee".into(), Value::default())]), &[], &[]),
        j.make(&ctx(), "DEMO-1", &Move { id: "31".into(), ..Move::default() }, &Fields::new()),
        Creator::create(&j, &ctx(), "DEMO", &IssueType { id: "1".into(), ..IssueType::default() }, &title, &[]).map(drop),
        j.link(&ctx(), "DEMO-1", &Relation { id: "1000 outward".into(), text: String::new() }, "DEMO-2"),
        Attacher::attach(&j, &ctx(), "DEMO-1", "a.txt", b"x").map(drop),
        ProjectEditor::edit(&j, &ctx(), "DEMO", Some("x"), None),
        ProjectRemover::remove(&j, &ctx(), "DEMO"),
        FieldEditor::attach(&j, &ctx(), "DEMO", "customfield_10012"),
        FieldEditor::remove(&j, &ctx(), "customfield_10012"),
    ];
    for w in writes {
        assert!(want(w, Code::RuleViolation).cause.contains("only for reading"));
    }
    assert_eq!((count.1.load(Ordering::SeqCst), s.writes()), (0, 0));
    // The reads work, also the ones with POST.
    let c = docket_core::testing::client(Arc::new(j), None);
    assert_eq!(c.projects(&ctx()).unwrap().projects.len(), 3);
    assert_eq!(c.search(&ctx(), "project = DEMO", 0, &[]).unwrap().issues.len(), 2);
}

#[test]
fn custom_fields_of_a_site() {
    let s = Server::new();
    let r = "projects: {DEMO: {}}\ndelete_fields: true\n";
    let c = with(s.config("full"), rules(r));
    let id = done(&c, c.plan_create_field(&ctx(), "Areas", "option", true)).key;
    let list = c.custom_fields(&ctx(), "").unwrap().text();
    assert!(list.contains(&format!("{id}  Areas  [option, several values]\n")) && list.contains("customfield_10014  Started at  [datetime]\n"), "{list}");
    let p = c.plan_attach_field(&ctx(), "DEMO", &id).unwrap();
    assert!(p.text().contains("other projects with the same field configuration in Jira change too"));
    done(&c, Ok(p));
    assert_eq!(c.custom_fields(&ctx(), "DEMO").unwrap().fields.len(), 2);
    want(c.plan_attach_field(&ctx(), "DEMO", &id), Code::Conflict);
    done(&c, c.plan_detach_field(&ctx(), "DEMO", &id));
    let p = c.plan_delete_field(&ctx(), &id).unwrap();
    assert!(p.text().contains("trash for 60 days"));
    done(&c, Ok(p));
    want(c.plan_delete_field(&ctx(), &id), Code::NotVisibleOrNotFound);
    assert!(want(c.plan_delete_field(&ctx(), "customfield_10014"), Code::ServiceRefused).cause.contains("locks this field"));
    assert!(want(c.plan_create_field(&ctx(), "reviewer", "person", false), Code::Conflict).cause.contains("customfield_10010"));
    assert!(want(client(&s, "full", false).plan_delete_field(&ctx(), "customfield_10010"), Code::RuleViolation).cause.contains("deletion"));
    assert_eq!(want(with(s.config("reader"), rules(r)).plan_create_field(&ctx(), "x", "text", false), Code::MissingPermission).missing, ["ADMINISTER"]);
    assert!(want(c.plan_add_status(&ctx(), "DEMO", "Wait"), Code::ServiceRefused).cause.contains("workflows"));
}

#[test]
fn names_for_the_fields_of_a_site() {
    let s = Service::new(Server::new().config("reader")).unwrap();
    // The text is a file with fields as it is.
    let text = s.custom_fields(&ctx(), "").unwrap().text();
    let own = parse_fields(FIELDS.as_bytes()).unwrap();
    let got = parse_fields(text.as_bytes()).unwrap();
    assert!(own.iter().all(|(n, f)| got.get(n) == Some(f)), "{text}");
    assert_eq!(s.custom_fields(&ctx(), "TEST").unwrap().fields[0].title, "Testers");
    assert!(parse_fields(s.custom_fields(&ctx(), "nothing like this").unwrap().text().as_bytes()).unwrap().is_empty());

    let s = Service::new(answer(
        r#"[
        {"id": "summary", "name": "Summary", "custom": false, "schema": {"type": "string"}},
        {"id": "customfield_1", "name": "Story Points (est.)", "schema": {"type": "number"}},
        {"id": "customfield_2", "name": "Story points / est", "schema": {"type": "number"}},
        {"id": "customfield_3", "name": "Priority", "schema": {"type": "option"}},
        {"id": "customfield_4", "name": "Updated", "schema": {"type": "date"}},
        {"id": "customfield_5", "name": "Команда QA", "schema": {"type": "array", "items": "option"}},
        {"id": "customfield_6", "name": "!!!", "schema": {"type": "string"}},
        {"id": "customfield_7", "name": "Null", "schema": {"type": "string"}},
        {"id": "customfield_8", "name": "Two\nevil: {id: customfield_99, type: text}", "schema": {"type": "string"}},
        {"id": "customfield_9", "name": "Start time\nbad: x", "schema": {"type": "datetime"}},
        {"id": "customfield_10", "name": "No schema"},
        {"id": "customfield_11", "name": "2nd reviewer", "schema": {"type": "user"}}
    ]"#,
    ))
    .unwrap();
    let text = s.custom_fields(&ctx(), "").unwrap().text();
    let got: Vec<_> = parse_fields(text.as_bytes()).unwrap().into_iter().map(|(n, f)| format!("{n} {} {}", f.id.trim_start_matches("customfield_"), f.kind)).collect();
    assert_eq!(
        got,
        [
            "field_2nd_reviewer 11 person",
            "field_6 6 text",
            "null_7 7 text",
            "priority_3 3 option",
            "story_points_est_1 1 number",
            "story_points_est_2 2 number",
            "two_evil_id_customfield_99_type_text 8 text",
            "updated_4 4 date",
            "команда_qa 5 option",
        ]
    );
    for l in ["# Start time\\nbad: x (customfield_9): this tool has no type for datetime\n", "# No schema (customfield_10): this tool has no type for it\n"] {
        assert!(text.contains(l), "{text}");
    }

    // The added number can make a name that another field has already.
    let s = Service::new(answer(
        r#"[
        {"id": "customfield_10010", "name": "Reviewer", "schema": {"type": "user"}},
        {"id": "customfield_10011", "name": "reviewer", "schema": {"type": "user"}},
        {"id": "customfield_10012", "name": "Reviewer 10010", "schema": {"type": "user"}},
        {"id": "customfield_10013", "name": "Reviewer 10010 10012", "schema": {"type": "user"}}
    ]"#,
    ))
    .unwrap();
    assert_eq!(parse_fields(s.custom_fields(&ctx(), "").unwrap().text().as_bytes()).unwrap().len(), 4);
}

#[test]
fn an_answer_of_another_program() {
    let page = "<html>Sign in</html>";
    let e: Error = with(answer(page), None).show(&ctx(), "DEMO-1", false).err().unwrap();
    assert_eq!(e.code(), Some(Code::ServiceUnavailable));
    assert_eq!(ACCOUNTS[0], "full");
}

/// An answer that lacks its list or the key of an issue must not look like an empty result or like half a list.
#[test]
fn an_answer_without_its_list() {
    type Ask = fn(&Client) -> Result<()>;
    let search: Ask = |c| c.search(&ctx(), "project = DEMO", 0, &[]).map(drop);
    let comments: Ask = |c| c.show(&ctx(), "DEMO-1", true).map(drop);
    let changelog: Ask = |c| c.changelog(&ctx(), "DEMO-1", &[]).map(drop);
    let projects: Ask = |c| c.projects(&ctx()).map(drop);
    let fields: Ask = |c| c.custom_fields(&ctx(), "").map(drop);
    let moves: Ask = |c| c.show(&ctx(), "DEMO-1", false).map(drop);
    let link: Ask = |c| c.plan_link(&ctx(), "DEMO-1", "blocks", "DEMO-2").map(drop);
    let people: Ask = |c| c.find_people(&ctx(), "ben").map(drop);
    let create: Ask = |c| c.plan_create(&ctx(), &new("Task", &[("title", "a")], &[])).map(drop);
    let issue = r#"{"issues":[{"fields":{"summary":"x"}}]}"#;
    let nameless = r#"{"values":[{"name":"x"}],"isLast":true}"#;
    // The number says which answer of this address is the wrong one.
    let cases: [(&str, usize, Ask, &[&str]); 15] = [
        ("/search/jql", 1, search, &["{}", "null", r#"{"issues":null}"#, issue]),
        ("/issue/DEMO-1/comment", 1, comments, &["{}", r#"{"comments":null,"total":0}"#]),
        ("/issue/DEMO-1/comment", 2, comments, &["{}"]),
        ("/changelog", 1, changelog, &["{}", r#"{"values":null}"#, r#"{"values":[{"id":"1"}],"isLast":true}"#]),
        ("/changelog", 2, changelog, &["{}"]),
        ("/project/search", 1, projects, &["{}", r#"{"values":null,"isLast":true}"#, nameless]),
        ("/project/search", 2, projects, &["{}"]),
        ("/permissions/project", 1, projects, &["{}", r#"{"projects":null}"#]),
        ("/field/search", 1, fields, &["{}", r#"{"values":null}"#]),
        ("/field/search", 2, fields, &["{}"]),
        ("/transitions", 1, moves, &["{}", r#"{"transitions":null}"#]),
        ("/issueLinkType", 1, link, &["{}", r#"{"issueLinkTypes":null}"#]),
        ("/user/search", 1, people, &["null"]),
        ("/issuetypes", 2, create, &["{}"]),
        ("/issue/DEMO-1", 1, moves, &["{}", r#"{"fields":{}}"#, r#"{"key":""}"#]),
    ];
    for (path, page, ask, bodies) in cases {
        for body in bodies {
            let s = Server::new();
            for n in 0..3 {
                s.add_comment("DEMO-1", &format!("more {n}"));
            }
            let (inner, seen, body) = (s.clone(), AtomicUsize::new(0), body.to_string());
            let wrong = move |r: &Wire| {
                use docket_base::http::Handler;
                if r.plain_path().ends_with(path) && seen.fetch_add(1, Ordering::SeqCst) + 1 == page {
                    return Response { status: 200, body: body.clone().into(), ..Response::default() };
                }
                inner.handle(r)
            };
            let c = with(Config { transport: Some(Arc::new(Fake(Arc::new(wrong)))), ..s.config("full") }, None);
            println!("{path} {page}");
            assert!(want(ask(&c), Code::ServiceUnavailable).cause.contains("has another form than docket knows"), "{path}");
        }
    }
}
