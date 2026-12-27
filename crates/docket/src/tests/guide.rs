//! What the guide shows and no command of the demo can give.

use super::*;
use docket_base::http::{Fake, LoseAnswers};
use docket_base::{Change, ConfirmProgram, Confirmer};
use docket_core::{Client, Config, Set};

fn guide() -> String {
    std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/guide.md")).unwrap()
}

/// Two refusals need another person or a bad connection.
#[test]
fn the_refusals() {
    let guide = guide();
    let server = jira::Server::new();
    let cut = LoseAnswers::new(Arc::new(Fake(Arc::new(server.clone()))), |r| r.method == "POST");
    let service = docket_jira::Service::new(docket_jira::Config { transport: Some(cut.clone()), ..server.config("full") }).unwrap();
    let e = env("", &Screen::default(), &Screen::default());
    let c = Client::new(Arc::new(service), Config { confirm: e.confirm, plans: e.plans, ..Config::default() }).unwrap();
    let ctx = Ctx::background();
    let check = |p: Plan| {
        let text = c.apply(&ctx, &p).unwrap_err().refusal().unwrap().text();
        assert!(guide.contains(&format!("```text\n{text}```")), "docs/guide.md does not show\n{text}");
    };
    let p = c.plan_move(&ctx, "DEMO-1", "To Do", &Set::new()).unwrap();
    server.change("DEMO-1", "status", "Review");
    check(p);
    let p = c.plan_comment(&ctx, "DEMO-1", "Fixed in version 1.4.").unwrap();
    cut.start();
    check(p);
}

/// The small program says yes to a comment and no to everything else.
#[test]
fn the_program_that_confirms() {
    let guide = guide();
    let text = guide.split("```sh\n").find(|b| b.starts_with("#!/bin/sh\n")).and_then(|b| b.split("```").next()).expect("there is no program");
    let path = script(&folder().join("ask-me"), text);
    let program = ConfirmProgram { path, args: vec![], env: vec![("PATH".into(), "/usr/bin:/bin".into())] };
    for (action, want) in [("add_comment", Answer::yes()), ("move_issue", Answer::no("only comments are allowed"))] {
        let p = Plan { action: action.into(), changes: vec![Change::new("x", "", r#""action":"add_comment""#)], payload: "{}".into(), ..Plan::default() };
        assert_eq!(program.confirm(&Ctx::background(), &p).unwrap(), want, "{action}");
    }
}

#[test]
fn the_files() {
    for (name, text) in [("rules.yaml", jira::RULES), ("fields.yaml", jira::FIELDS)] {
        assert!(guide().contains(&format!("```yaml\n{text}")), "docs/guide.md does not show {name}");
    }
}
