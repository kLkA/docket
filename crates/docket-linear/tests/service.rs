//! The module against its fake, without the core.

use docket_base::http::{Headers, Response};
use docket_base::json::{map, Value as Json};
use docket_base::{static_token, Can, Code, Ctx, Refusal, Result, Time};
use docket_core::Service as _;
use docket_core::{
    Attacher, CommentReader, Commenter, Creator, Editor, Fields, Finder, Historian, IssueType, Item, Linker, Mover, NewProject, ProjectCreator, ProjectEditor, ProjectReader, ProjectRemover, Relation,
    Searcher, StatusEditor, Value,
};
use docket_linear::fake::{id, token, Server, SIGNATURE};
use docket_linear::{Config, Service};
use std::sync::{Arc, Mutex};

fn ctx() -> Ctx {
    Ctx::background()
}

fn open(cfg: Config) -> Service {
    Service::new(cfg).unwrap()
}

fn fresh() -> (Server, Service) {
    let s = Server::new();
    let m = open(s.config("linear"));
    (s, m)
}

#[track_caller]
fn want<T>(got: Result<T>, code: Code, text: &str) -> Refusal {
    let e = got.err().expect("a refusal");
    let r = e.refusal().unwrap_or_else(|| panic!("no refusal: {e}")).clone();
    assert!(r.code == code && r.text().contains(text), "got {}, want {code} with {text:?}", r.text());
    assert_eq!(r.service, "linear");
    r
}

fn json(status: u16, body: &str) -> Response {
    Response { status, headers: Headers::default(), body: body.into() }
}

fn failure(path: &str, kind: &str, text: &str) -> Response {
    let more = map([("type", kind.into()), ("userPresentableMessage", text.into())]);
    let error = map([("message", "raw".into()), ("path", [path].into_iter().collect()), ("extensions", more)]);
    Response::of(200, &map([("data", Json::Null), ("errors", Json::Array(vec![error]))]))
}

fn set(pairs: &[(&str, &str)]) -> Fields {
    pairs.iter().map(|(k, v)| (k.to_string(), Value::text(*v))).collect()
}

fn names(all: &[&str]) -> Vec<String> {
    all.iter().map(|s| s.to_string()).collect()
}

#[test]
fn an_issue() {
    let (_, m) = fresh();
    let i = m.issue(&ctx(), "GARDEN-1").unwrap();
    let want = "GARDEN-1: The hose leaks
https://linear.app/demo/issue/GARDEN-1
  -, status In Progress, updated 2030-01-02T10:00:00Z
  reporter: Ben Demo (00000000-0000-4000-8000-000000000002), created 2030-01-01T08:00:00Z
  labels: needs docs
  assignee: Ana Demo (00000000-0000-4000-8000-000000000001)
  due_date: -
  estimate: -
  linear_project: -
  parent: -
  priority: High

Water runs out at the tap.
";
    assert_eq!(i.text(), want);
    let moves = m.moves(&ctx(), "GARDEN-1").unwrap();
    assert_eq!(moves.iter().map(|x| (x.to.as_str(), x.done)).collect::<Vec<_>>(), [("Triage", false), ("Todo", false), ("In Review", false), ("Done", true), ("Canceled", true)]);
    let (comments, more) = CommentReader::list(&m, &ctx(), "GARDEN-1").unwrap();
    assert!(!more);
    assert_eq!(comments.iter().map(|c| (c.author.as_str(), c.body.as_str())).collect::<Vec<_>>(), [("Ben Demo", "I saw it too."), ("Ana Demo", "A new ring is on the way.")]);
}

#[test]
fn one_comment() {
    let (_, m) = fresh();
    assert_eq!(m.comment(&ctx(), "GARDEN-1", &id(41)).unwrap().body, "I saw it too.");
    want(m.comment(&ctx(), "GARDEN-2", &id(41)), Code::NotFound, "belongs to something else");
    want(m.comment(&ctx(), "GARDEN-1", &id(43)), Code::NotVisibleOrNotFound, "the comment");
    want(m.comment(&ctx(), "GARDEN-1", "41"), Code::InvalidInput, "not the id of a comment");
}

/// An API key goes into the header as it is, and only a token of OAuth has the word Bearer.
#[test]
fn the_form_of_the_token() {
    let s = Server::new();
    open(s.config("linear")).account(&ctx()).unwrap();
    let oauth = format!("oauth_{}", token("linear"));
    let a = open(Config { oauth: true, token: Some(static_token(&oauth)), ..s.config("linear") }).account(&ctx()).unwrap();
    assert_eq!(a.to_string(), "Ana Demo (user 00000000-0000-4000-8000-000000000001) at https://linear.app/demo");
    let got = s.requests();
    assert_eq!([&got[0].authorization, &got[1].authorization], [&token("linear"), &format!("Bearer {oauth}")]);
}

#[test]
fn errors_with_the_status_200() {
    use Code::*;
    for (kind, read, write) in [
        ("authentication error", TokenRejected, TokenRejected),
        ("forbidden", NotVisibleOrNotFound, NoAccess),
        ("invalid input", NotVisibleOrNotFound, InvalidInput),
        ("user error", NotVisibleOrNotFound, InvalidInput),
        ("ratelimited", RateLimited, RateLimited),
        ("feature not accessible", ServiceRefused, ServiceRefused),
        ("usage limit exceeded", ServiceRefused, ServiceRefused),
        ("graphql error", ServiceRefused, ServiceRefused),
        ("internal error", ServiceUnavailable, OutcomeUnknown),
        ("lock timeout", ServiceUnavailable, OutcomeUnknown),
        ("something new", ServiceRefused, ServiceRefused),
        ("", NotVisibleOrNotFound, OutcomeUnknown),
    ] {
        let (s, m) = fresh();
        s.answer("Issue", failure("issue", kind, "The text of Linear"));
        let r = want(m.issue(&ctx(), "GARDEN-1"), read, "The text of Linear");
        assert_eq!((r.http_status, r.service_code.as_str()), (200, kind));
        s.answer("CommentCreate", failure("commentCreate", kind, "The text of Linear"));
        want(m.add_comment("x"), write, "The text of Linear");
    }
}

trait Short {
    fn add_comment(&self, text: &str) -> Result<String>;
}

impl Short for Service {
    fn add_comment(&self, text: &str) -> Result<String> {
        Commenter::add(self, &ctx(), "GARDEN-1", text)
    }
}

/// A mutation can have run although its answer has an error, so docket must not say that nothing happened.
#[test]
fn a_part_of_an_answer() {
    let (s, m) = fresh();
    s.answer(
        "CommentCreate",
        json(200, r#"{"data":{"commentCreate":{"success":true,"comment":null}},"errors":[{"message":"x","path":["commentCreate","comment"],"extensions":{"type":"invalid input"}}]}"#),
    );
    want(m.add_comment("x"), Code::OutcomeUnknown, "gave no id");
    s.answer("CommentCreate", json(200, r#"{"data":{"commentCreate":{"success":false,"comment":null}}}"#));
    want(m.add_comment("x"), Code::ServiceRefused, "it gives no reason");
    // A read with a missing part is no answer: an empty field would look like a field without a value.
    s.answer("Issue", json(200, r#"{"data":{"issue":{"identifier":"GARDEN-1"}},"errors":[{"message":"x","path":["issue","labels"],"extensions":{"type":"internal error"}}]}"#));
    want(m.issue(&ctx(), "GARDEN-1"), Code::ServiceUnavailable, "failed on its side");
    for body in ["<html>", "[]", r#"{"data":{}}"#, "{}", r#"{"data":{"issue":7,"commentCreate":7}}"#, r#"{"errors":[{"message":7}]}"#] {
        s.answer("Issue", json(200, body));
        want(m.issue(&ctx(), "GARDEN-1"), Code::ServiceUnavailable, "");
        s.answer("CommentCreate", json(200, body));
        want(m.add_comment("x"), Code::OutcomeUnknown, "");
    }
    s.answer("CommentCreate", json(503, ""));
    want(m.add_comment("x"), Code::OutcomeUnknown, "failed during the write");
}

#[test]
fn the_rate_limit() {
    let r = want(open(Server::new().config("linear-busy")).account(&ctx()), Code::RateLimited, "too many calls");
    assert_eq!((r.retry_after_seconds, r.service_code.as_str()), (30, "RATELIMITED"));
    // Without Retry-After the reset time of the limit that is used up counts. It is in milliseconds. The status can be 200 or 400 too, so the
    // code counts.
    let at = |seconds: i64| (Time::now().add(seconds * 1_000_000_000).seconds * 1000).to_string();
    let (s, m) = fresh();
    for status in [200, 400, 429] {
        let answer = json(status, r#"{"errors":[{"message":"x","extensions":{"code":"RATELIMITED"}}]}"#)
            .with("X-RateLimit-Requests-Remaining", "12")
            .with("X-RateLimit-Requests-Reset", &at(3600))
            .with("X-RateLimit-Complexity-Remaining", "0")
            .with("X-RateLimit-Complexity-Reset", &at(90));
        s.answer("Issue", answer);
        let r = want(m.issue(&ctx(), "GARDEN-1"), Code::RateLimited, "too many calls");
        assert!((85..=90).contains(&r.retry_after_seconds), "{status}: {}", r.retry_after_seconds);
    }
}

#[test]
fn the_token_is_never_shown() {
    let secret = token("linear");
    let s = Server::new();
    let seen = Arc::new(Mutex::new(String::new()));
    let to = seen.clone();
    let m = open(Config { trace: Some(Arc::new(move |t| *to.lock().unwrap() += &format!("{t}\n{}\n", t.to_json().plain()))), ..s.config("linear") });
    m.attach(&ctx(), "GARDEN-1", "a.txt", b"one").unwrap();
    let note = |r: Refusal| *seen.lock().unwrap() += &format!("{}{r}{r:?}{}", r.text(), r.to_json().plain());
    // The service can repeat the token in an error.
    for status in [200, 401, 500] {
        s.answer("Issue", Response { status, ..failure("issue", "", &format!("the key {secret} is wrong")) });
        note(m.issue(&ctx(), "GARDEN-1").unwrap_err().refusal().unwrap().clone());
    }
    s.answer("PUT", Response::status(403));
    note(want(m.attach(&ctx(), "GARDEN-1", "a.txt", b"one"), Code::ServiceRefused, "nothing was added to the issue"));
    let place = r#"{"data":{"fileUpload":{"success":true,"uploadFile":{"uploadUrl":"https://a b/?signature=invented-signature","assetUrl":"https://a.example/1"}}}}"#;
    s.answer("FileUpload", json(200, place));
    note(want(m.attach(&ctx(), "GARDEN-1", "a.txt", b"one"), Code::ServiceUnavailable, "the address for the file is not valid"));
    let seen = seen.lock().unwrap();
    for hidden in [secret.as_str(), SIGNATURE] {
        assert!(!seen.contains(hidden), "{hidden} is in: {seen}");
    }
    // A trace names the operation, because every call has the same path.
    for line in ["POST /graphql#Issue 200", "POST /graphql#AttachmentCreate 200", "[secret]"] {
        assert!(seen.contains(line), "no {line} in: {seen}");
    }
    // The storage is another server, so it gets no token.
    let got = s.requests();
    assert!(got.iter().any(|r| r.name == "PUT") && got.iter().all(|r| (r.name == "PUT") == r.authorization.is_empty()), "{got:?}");
}

#[test]
fn a_file() {
    let (s, m) = fresh();
    assert!(!m.attach(&ctx(), "GARDEN-1", "a.unknown", b"one").unwrap().is_empty());
    assert_eq!(s.file("GARDEN-1", "a.unknown").as_deref(), Some("one"));
    for (status, code) in [(413, Code::TooLarge), (500, Code::ServiceUnavailable), (403, Code::ServiceRefused)] {
        s.answer("PUT", Response::status(status));
        want(m.attach(&ctx(), "GARDEN-1", "b.txt", b"one"), code, "nothing was added to the issue");
    }
    assert_eq!(s.file("GARDEN-1", "b.txt"), None);
}

#[test]
fn pages() {
    let (s, m) = fresh();
    let many = |word: &str| (0..7).map(|n| format!("{word} {n}")).collect::<Vec<_>>();
    s.comment("GARDEN-1", &many("comment"));
    s.label("GARDEN-1", &many("label"));
    s.per_page(2);
    let (all, more) = CommentReader::list(&m, &ctx(), "GARDEN-1").unwrap();
    assert_eq!((all.len(), all[0].body.as_str(), all[8].body.as_str(), more), (9, "I saw it too.", "comment 6", false));
    assert_eq!(m.issue(&ctx(), "GARDEN-1").unwrap().labels.len(), 8);
    s.per_page(1);
    for (limit, more, n) in [(1, true, 1), (2, false, 2), (50, false, 2)] {
        let r = m.search(&ctx(), "{}", limit).unwrap();
        assert_eq!((r.more, r.issues.len()), (more, n), "{limit}");
        assert!(r.issues[0].labels.contains(&"label 6".to_string()));
    }
    assert_eq!(ProjectReader::list(&m, &ctx()).unwrap().projects.len(), 2);
    // A server that gives the same place again must not hold docket forever.
    s.answer("Teams", json(200, r#"{"data":{"teams":{"nodes":[],"pageInfo":{"hasNextPage":true,"endCursor":"a"}}}}"#));
    want(ProjectReader::list(&m, &ctx()), Code::ServiceUnavailable, "no new place to read from");
}

/// An answer that lacks its list, the end of the list or the key of an entry must not look like an empty result or like half a list.
#[test]
fn an_answer_without_its_list() {
    type Ask = fn(&Service) -> Result<usize>;
    let issue: Ask = |m| m.issue(&ctx(), "GARDEN-1").map(|_| 0);
    let search: Ask = |m| m.search(&ctx(), "{}", 50).map(|r| r.issues.len());
    let words: Ask = |m| m.search(&ctx(), "hose", 50).map(|r| r.issues.len());
    let comments: Ask = |m| CommentReader::list(m, &ctx(), "GARDEN-1").map(|r| r.0.len());
    let history: Ask = |m| m.history(&ctx(), "GARDEN-1").map(|r| r.entries.len());
    let teams: Ask = |m| ProjectReader::list(m, &ctx()).map(|r| r.projects.len());
    let team: Ask = |m| m.loss(&ctx(), "GARDEN").map(|r| r.items.len());
    let moves: Ask = |m| m.moves(&ctx(), "GARDEN-1").map(|r| r.len());
    let people: Ask = |m| m.find(&ctx(), "ben").map(|r| r.people.len());
    let labels: Ask = |m| Editor::edit(m, &ctx(), "GARDEN-1", &Fields::new(), &names(&["leak"]), &[]).map(|_| 0);
    let project: Ask = |m| Editor::edit(m, &ctx(), "GARDEN-1", &set(&[("linear_project", "Spring planting")]), &[], &[]).map(|_| 0);
    let page = r#""pageInfo":{"hasNextPage":false}"#;
    // A whole list without entries is a success. Without one of its parts it is a refusal.
    for (operation, before, after, ask) in [
        ("Issues", r#"{"issues":"#, "}", search),
        ("SearchIssues", r#"{"searchIssues":"#, "}", words),
        ("IssuePart", r#"{"issue":{"comments":"#, "}}", comments),
        ("IssuePart", r#"{"issue":{"history":"#, "}}", history),
        ("Teams", r#"{"teams":"#, "}", teams),
        ("Users", r#"{"users":"#, "}", people),
    ] {
        let (s, m) = fresh();
        let with = |inner: &str| s.answer(operation, json(200, &format!(r#"{{"data":{before}{inner}{after}}}"#)));
        with(&format!(r#"{{"nodes":[],{page}}}"#));
        assert_eq!(ask(&m).unwrap(), 0, "{operation}");
        for inner in [
            "null".into(),
            "{}".into(),
            format!("{{{page}}}"),
            format!(r#"{{"nodes":null,{page}}}"#),
            r#"{"nodes":[]}"#.into(),
            r#"{"nodes":[],"pageInfo":{}}"#.into(),
            format!(r#"{{"nodes":[{{}}],{page}}}"#),
        ] {
            with(&inner);
            want(ask(&m), Code::ServiceUnavailable, "has another form than docket knows");
        }
    }
    for (operation, body, ask) in [
        ("Issue", r#"{"issue":null}"#.to_string(), issue),
        ("Issue", r#"{"issue":{"title":"x"}}"#.into(), issue),
        ("Moves", r#"{"issue":{"state":{"id":"a","type":"started"},"team":{}}}"#.into(), moves),
        ("Moves", r#"{"issue":{"team":{"states":{"nodes":[]}}}}"#.into(), moves),
        ("Team", format!(r#"{{"teams":{{"nodes":[{{"id":"a","key":"GARDEN","states":{{"nodes":[]}}}}],{page}}}}}"#), team),
        ("Team", format!(r#"{{"teams":{{"nodes":[{{"id":"a","key":"GARDEN","issueCount":1}}],{page}}}}}"#), team),
        ("Labels", format!(r#"{{"issueLabels":{{{page}}}}}"#), labels),
        ("TeamProjects", format!(r#"{{"teams":{{"nodes":[{{"key":"GARDEN"}}],{page}}}}}"#), project),
    ] {
        let (s, m) = fresh();
        s.answer(operation, json(200, &format!(r#"{{"data":{body}}}"#)));
        want(ask(&m), Code::ServiceUnavailable, "has another form than docket knows");
        assert_eq!(s.writes(), 0, "{operation}");
    }
    // The second page of a list inside an issue.
    let (s, m) = fresh();
    s.label("GARDEN-1", &names(&["a", "b", "c"]));
    s.per_page(2);
    s.answer("IssuePart", json(200, r#"{"data":{"issue":{}}}"#));
    want(issue(&m), Code::ServiceUnavailable, "the answer has no labels");
    // A write that gives no id has landed.
    s.answer("CommentCreate", json(200, r#"{"data":{"commentCreate":{"success":true,"comment":{}}}}"#));
    want(m.add_comment("x"), Code::OutcomeUnknown, "gave no id");
}

#[test]
fn an_empty_field_is_null_in_json() {
    let (_, m) = fresh();
    let i = m.issue(&ctx(), "GARDEN-2").unwrap().to_json();
    assert_eq!(i.get("fields").plain(), r#"{"assignee":[],"due_date":null,"estimate":null,"linear_project":null,"parent":null,"priority":null}"#);
}

#[test]
fn a_limit_for_comments() {
    let (s, m) = fresh();
    s.comment("GARDEN-1", &(0..1100).map(|n| format!("comment {n}")).collect::<Vec<_>>());
    let (all, more) = CommentReader::list(&m, &ctx(), "GARDEN-1").unwrap();
    assert_eq!((all.len(), all[999].body.as_str(), more), (1000, "comment 1099", true));
}

#[test]
fn search() {
    let (_, m) = fresh();
    for (query, key) in [
        ("beans", "GARDEN-2"),
        (r#"{"title": {"containsIgnoreCase": "HOSE"}}"#, "GARDEN-1"),
        (r#" {"or": [{"state": {"type": {"eq": "unstarted"}}}]}"#, "GARDEN-2"),
        (r#"{"priority": {"eq": 2.0}}"#, "GARDEN-1"),
    ] {
        let r = m.search(&ctx(), query, 50).unwrap();
        assert_eq!(r.issues.iter().map(|i| i.key.as_str()).collect::<Vec<_>>(), [key], "{query}");
    }
    want(m.search(&ctx(), r#"{"state": "#, 50), Code::InvalidInput, "not valid JSON");
    want(m.search(&ctx(), r#"{"colour": {"eq": "red"}}"#, 50), Code::InvalidInput, "colour");
}

#[test]
fn an_edit() {
    let (_, m) = fresh();
    let mut fields = set(&[("due_date", "2030-07-31"), ("priority", "urgent"), ("estimate", "3"), ("parent", "GARDEN-2"), ("linear_project", "spring planting"), ("description", "")]);
    fields.insert("assignee".into(), Value(vec![Item { id: id(2), text: "Ben Demo".into() }]));
    m.check_values(&fields).unwrap();
    Editor::edit(&m, &ctx(), "GARDEN-1", &fields, &names(&["leak"]), &names(&["needs docs"])).unwrap();
    let i = m.issue(&ctx(), "GARDEN-1").unwrap();
    for (k, v) in [
        ("due_date", "2030-07-31"),
        ("priority", "Urgent"),
        ("assignee", "Ben Demo (00000000-0000-4000-8000-000000000002)"),
        ("estimate", "3"),
        ("parent", "GARDEN-2"),
        ("linear_project", "Spring planting"),
        ("labels", "leak"),
        ("description", ""),
    ] {
        assert_eq!(i.value(k).to_string(), v, "{k}");
    }
    let empty = set(&[("due_date", ""), ("priority", ""), ("assignee", ""), ("estimate", ""), ("parent", ""), ("linear_project", "")]);
    Editor::edit(&m, &ctx(), "GARDEN-1", &empty, &[], &[]).unwrap();
    let i = m.issue(&ctx(), "GARDEN-1").unwrap();
    assert!(i.fields.values().all(Value::is_empty), "{:?}", i.fields);
    for (k, bad) in [("priority", "5"), ("estimate", "65"), ("estimate", "-1"), ("estimate", "1.5")] {
        want(m.check_values(&set(&[(k, bad)])), Code::InvalidInput, "");
    }
    for label in ["Leak", "area"] {
        want(Editor::edit(&m, &ctx(), "GARDEN-1", &Fields::new(), &names(&[label]), &[]), Code::InvalidInput, "the team GARDEN has no label");
    }
    want(Editor::edit(&m, &ctx(), "GARDEN-1", &set(&[("linear_project", "Autumn")]), &[], &[]), Code::InvalidInput, "the team GARDEN has no project \"Autumn\" in Linear");
}

#[test]
fn a_new_issue() {
    let (_, m) = fresh();
    let key = Creator::create(&m, &ctx(), "GARDEN", &IssueType::default(), &set(&[("title", "Cut the hedge"), ("priority", "low")]), &names(&["leak", "needs docs"])).unwrap();
    let i = m.issue(&ctx(), &key).unwrap();
    assert_eq!((key.as_str(), i.title.as_str(), i.value("priority").to_string(), i.labels), ("GARDEN-3", "Cut the hedge", "Low".into(), names(&["leak", "needs docs"])));
    want(Creator::create(&m, &ctx(), "ORCHARD", &IssueType::default(), &set(&[("title", "x")]), &[]), Code::NotVisibleOrNotFound, "the team ORCHARD does not exist");
}

#[test]
fn the_triage_needs_a_priority() {
    let (s, m) = fresh();
    s.change("GARDEN-2", "status", "Triage");
    let moves = m.moves(&ctx(), "GARDEN-2").unwrap();
    assert!(moves.iter().all(|x| x.takes == ["priority"] && x.needs[0].name == "priority"));
    let todo = moves.iter().find(|x| x.to == "Todo").unwrap();
    m.make(&ctx(), "GARDEN-2", todo, &set(&[("priority", "Low")])).unwrap();
    let i = m.issue(&ctx(), "GARDEN-2").unwrap();
    assert_eq!((i.status.as_str(), i.value("priority").to_string()), ("Todo", "Low".into()));
    assert!(m.moves(&ctx(), "GARDEN-2").unwrap().iter().all(|x| x.needs.is_empty()));
}

#[test]
fn links() {
    let (s, m) = fresh();
    let all = m.relations(&ctx()).unwrap();
    assert_eq!(all.iter().map(|r| r.text.as_str()).collect::<Vec<_>>(), ["blocks", "is blocked by", "is related to"]);
    let link = |key: &str, r: &Relation, to: &str| m.link(&ctx(), key, r, to);
    link("GARDEN-1", &all[1], "GARDEN-2").unwrap();
    let relation = |key: &str| m.issue(&ctx(), key).unwrap().links.iter().map(|l| format!("{} {} [{}]", l.relation, l.key, l.status)).collect::<Vec<_>>();
    assert_eq!((relation("GARDEN-1"), relation("GARDEN-2")), (names(&["is blocked by GARDEN-2 [Todo]"]), names(&["blocks GARDEN-1 [In Progress]"])));
    // Linear would replace the first link.
    let n = s.writes();
    want(link("GARDEN-1", &all[2], "GARDEN-2"), Code::Conflict, "could replace it");
    assert_eq!(s.writes(), n);
}

#[test]
fn history() {
    let (s, m) = fresh();
    s.per_page(2);
    let want = "2030-01-01T11:00:00Z  Ben Demo  status: Todo -> In Progress
2030-01-01T11:00:00Z  Ben Demo  assignee: - -> Ana Demo
2030-01-01T12:00:00Z  Rain bot  priority: - -> High
2030-01-01T12:00:00Z  Rain bot  labels: - -> needs docs
2030-01-01T12:00:00Z  Rain bot  description: - -> (changed; Linear does not give the text)
2030-01-01T13:00:00Z  Ana Demo  estimate: - -> 3
2030-01-01T13:00:00Z  Ana Demo  due_date: - -> 2030-02-01
2030-01-01T13:00:00Z  Ana Demo  links: - -> blocks GARDEN-2
2030-01-01T13:00:00Z  Ana Demo  links: blocks GARDEN-2 -> -
";
    assert_eq!(m.history(&ctx(), "GARDEN-1").unwrap().text(), want);
}

#[test]
fn rights() {
    let s = Server::new();
    let can = |account: &str, project: &str, key: &str, name: &str| m_rights(&s, account, project, key).into_iter().find(|a| a.name == name).unwrap();
    for (account, project, name, can_do, text) in [
        ("linear", "GARDEN", "edit-statuses", Can::Yes, ""),
        ("linear", "KITCHEN", "create", Can::No, "a team that is not retired"),
        ("linear-reader", "GARDEN", "comment", Can::No, "write (permission of the API key)"),
        ("linear-reader", "GARDEN", "show", Can::Yes, ""),
        ("linear-member", "GARDEN", "comment", Can::Yes, ""),
        ("linear-member", "GARDEN", "edit-project", Can::No, "team owner"),
        ("linear-member", "GARDEN", "delete-project", Can::No, "team owner or workspace admin"),
        ("linear-member", "", "edit-project", Can::Unknown, "does not say if the permission write is enough"),
        ("linear", "", "edit-project", Can::Partly, "name one to be sure"),
        ("linear-unnamed", "GARDEN", "comment", Can::Unknown, "--option permissions="),
    ] {
        let a = can(account, project, "", name);
        assert!(a.can == can_do && format!("{}{}", a.note, a.missing.join(",")).contains(text), "{account} {project} {name}: {a:?}");
    }
    s.change("GARDEN-1", "archivedAt", "2030-01-05T00:00:00Z");
    assert_eq!(can("linear", "", "GARDEN-1", "comment").missing, ["an issue that is not in the archive"]);
    want(open(s.config("linear-expired")).rights(&ctx(), "", ""), Code::TokenRejected, "did not accept the token");
    want(open(s.config("linear-guest")).rights(&ctx(), "", "GARDEN-1"), Code::NotVisibleOrNotFound, "GARDEN-1 does not exist");
    want(open(s.config("linear-reader")).add_comment("x"), Code::NoAccess, "does not allow this call");
}

fn m_rights(s: &Server, account: &str, project: &str, key: &str) -> Vec<docket_base::Ability> {
    open(s.config(account)).rights(&ctx(), project, key).unwrap().abilities
}

#[test]
fn projects() {
    let (_, m) = fresh();
    assert_eq!(ProjectReader::list(&m, &ctx()).unwrap().text(), "GARDEN  [admin]  Garden\nKITCHEN  [read, archived]  Kitchen\n");
    assert!(m.project(&ctx(), "GARDEN").unwrap().text().contains("  statuses: Triage, Todo, In Progress, In Review, Done, Canceled\n"));
    assert!(m.field_reader().is_none() && m.info().lacks == [("edit-fields", "Linear has no custom fields")]);
    let new = NewProject { key: "ORCHARD".into(), title: "Orchard".into(), ..NewProject::default() };
    assert_eq!(ProjectCreator::create(&m, &ctx(), &new).unwrap(), "ORCHARD");
    ProjectEditor::edit(&m, &ctx(), "ORCHARD", None, Some("Trees")).unwrap();
    StatusEditor::add(&m, &ctx(), "ORCHARD", "Picking").unwrap();
    m.rename(&ctx(), "ORCHARD", "todo", "Later").unwrap();
    want(m.rename(&ctx(), "ORCHARD", "Never", "x"), Code::InvalidInput, "not exactly one status");
    let p = m.project(&ctx(), "ORCHARD").unwrap();
    assert_eq!((p.title.as_str(), p.description.as_str(), p.statuses.join(", ").as_str()), ("Orchard", "Trees", "Later, In Progress, Picking, Done"));
    assert_eq!(m.loss(&ctx(), "GARDEN").unwrap().items[0].value, "2");
    ProjectRemover::remove(&m, &ctx(), "ORCHARD").unwrap();
    want(m.project(&ctx(), "ORCHARD"), Code::NotVisibleOrNotFound, "the team ORCHARD does not exist");
}

#[test]
fn people() {
    let (_, m) = fresh();
    assert_eq!(m.find(&ctx(), "BEN").unwrap().people.len(), 2);
    assert_eq!(m.find(&ctx(), "ana@demo.example").unwrap().people[0].name, "Ana Demo");
    assert_eq!(m.person(&ctx(), &id(2)).unwrap().name, "Ben Demo");
    want(m.person(&ctx(), &id(9)), Code::NotVisibleOrNotFound, "the person");
    want(m.person(&ctx(), "ben"), Code::InvalidInput, "not the id of a person");
}

#[test]
fn the_address() {
    let s = Server::new();
    let new = |address: &str| Service::new(Config { address: address.into(), ..s.config("linear") });
    for bad in [
        "",
        "https://linear.app",
        "https://linear.app/",
        "https://api.linear.app/graphql",
        "http://linear.app/demo",
        "https://linear.app/demo/team/GARDEN",
        "https://linear.app.example/demo",
        "https://linear.app/-demo",
    ] {
        want(new(bad), Code::InvalidInput, "not the address of a workspace");
    }
    want(new("https://linear.app/other/").unwrap().account(&ctx()), Code::InvalidInput, "the token belongs to the workspace demo");
    new("https://linear.app/Demo").unwrap().account(&ctx()).unwrap();
    let cfg = Config { api_url: String::new(), ..s.config("linear") };
    assert_eq!(open(cfg.clone()).endpoint(), "https://api.linear.app");
    want(Service::new(Config { permissions: names(&["all"]), ..cfg.clone() }), Code::InvalidInput, "use one or more of: full, read");
    want(Service::new(Config { token: None, ..cfg }), Code::TokenMissing, "no token source");
}

#[test]
fn read_only() {
    let s = Server::new();
    let m = open(Config { read_only: true, ..s.config("linear") });
    want(m.add_comment("x"), Code::RuleViolation, "only for reading");
    want(m.attach(&ctx(), "GARDEN-1", "a.txt", b"x"), Code::RuleViolation, "only for reading");
    assert_eq!((s.writes(), s.requests().len()), (0, 0));
    assert_eq!(m.issue(&ctx(), "GARDEN-1").unwrap().key, "GARDEN-1");
}

/// Linear refuses a query that costs more than 10,000 points. The fake computes the cost in the way of the documentation.
#[test]
fn the_cost_of_a_query() {
    let (s, m) = fresh();
    m.issue(&ctx(), "GARDEN-1").unwrap();
    m.moves(&ctx(), "GARDEN-1").unwrap();
    CommentReader::list(&m, &ctx(), "GARDEN-1").unwrap();
    m.search(&ctx(), "{}", 1000).unwrap();
    m.search(&ctx(), "beans", 1000).unwrap();
    m.history(&ctx(), "GARDEN-1").unwrap();
    m.project(&ctx(), "GARDEN").unwrap();
    let got = s.requests();
    assert!(got.len() >= 8 && got.iter().all(|r| r.cost > 0.0 && r.cost <= 5000.0), "{got:?}");
}
