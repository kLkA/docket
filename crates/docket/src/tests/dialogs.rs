use super::*;
use docket_base::dialog::testing::Host;
use docket_kanboard::fake as kanboard;
use docket_vikunja::fake as vikunja;

impl Desk {
    /// Runs the command dialog with a host.
    fn dialog(&self, args: &[&str]) -> Host {
        let app = app(self.keys.clone(), vec![]);
        let e = self.env("", &Screen::default(), &Screen::default());
        let args: Vec<String> = [&["dialog"], args].concat().iter().map(|a| a.to_string()).collect();
        Host::start(move |input, out| {
            run(&app, &Ctx::background(), &args, Env { input: Input::new(input), out: Out::new(out), ..e });
            Ok(())
        })
    }

    #[track_caller]
    fn described(&self, args: &[&str]) -> Vec<Value> {
        self.json(&[&["describe"], args].concat()).get("profiles").list().to_vec()
    }
}

/// The first question of a step.
#[track_caller]
fn q(m: &Value) -> &Value {
    m.get("questions").list().first().unwrap_or_else(|| panic!("{m:?}"))
}

#[track_caller]
fn is(m: &Value, key: &str, want: &str) {
    assert_eq!(m.get(key).text(), want, "{m:?}");
}

fn code<'a>(m: &'a Value, question: &str) -> &'a str {
    m.get("errors").get(question).get("code").text()
}

#[test]
fn login_through_a_host() {
    let (d, s) = (Desk::new(), site());
    let mut h = d.dialog(&["login"]);
    let m = h.open("", &[("address", s.url(), "a folder")]);
    is(&m, "step", "tracker");
    is(&q(&m).get("options").list()[0], "title", "Jira Cloud");
    assert_eq!(q(&m).get("options").list().iter().map(|o| o.get("title").text()).collect::<Vec<_>>(), ["Jira Cloud", "Vikunja", "Kanboard", "Linear"]);
    assert_eq!(m.get("of").int(), Some(4));
    let m = h.answer("tracker", &[("tracker", "jira")]);
    is(&m, "title", "Connect Jira Cloud");
    is(&m, "about", "Jira Cloud");
    is(q(&m).get("suggested"), "origin", "a folder");
    let m = h.answer("address", &[("address", "http://127.0.0.1:1"), ("account", jira::EMAIL)]);
    assert_eq!(code(&m, "address"), "network", "{m:?}");
    let m = h.answer("address", &[("address", &format!("{}/", s.url())), ("account", jira::EMAIL)]);
    is(&m, "step", "token");
    is(&m, "about", &format!("Jira Cloud, {}", s.url().trim_start_matches("http://")));
    is(q(&m).get("link"), "title", "Create a token");
    const CANARY: &str = "canary-token-0123456789";
    let m = h.secret("token", "token", CANARY);
    assert_eq!((m.get("step").text(), code(&m, "token")), ("token", "token_rejected"));
    let m = h.secret("token", "token", &jira::token("full"));
    is(&m, "step", "name");
    is(q(&m), "default", "jira");
    is(m.get("report"), "account", "Ana Demo");
    let can = m.get("report").get("can").list().iter().find(|c| c.get("title").text() == "Read issues").unwrap();
    is(can, "answer", "In some projects");
    assert!(d.keys.len() == 0 && d.described(&[]).is_empty(), "something is stored before the last step");
    assert_eq!(code(&h.answer("name", &[("name", "Not good")]), "name"), "invalid_input");
    let m = h.answer("name", &[("name", "work")]);
    assert_eq!((m.get("result").text(), m.get("profile").text()), ("done", "work"));
    assert_eq!(d.keys.of("work"), jira::token("full"));
    d.ok(&["show", "DEMO-1", "--profile", "work"]);
    let shown = h.all.clone();
    h.wait().unwrap();
    let all = d.written() + &shown;
    for secret in [CANARY, &jira::token("full")] {
        assert!(!all.contains(secret), "a token is in a file or in an answer");
    }
    assert!(all.contains(r#""command":"dialog""#), "the log was not searched");
}

#[test]
fn login_again() {
    let (mut d, s) = (Desk::new(), site());
    d.login("work", s.url(), &["--project", "DEMO"]);
    d.keys.set("work", "an-old-token");
    let p = &d.described(&["--check"])[0];
    assert!(p.get("state").text() == "rejected" && !p.get("problem").text().is_empty(), "{p:?}");
    let mut h = d.dialog(&["login-again"]);
    let m = h.open("work", &[]);
    is(&m, "title", "Reconnect work");
    assert_eq!((m.get("step").text(), m.get("of").int(), m.get("back").bool()), ("token", Some(1), Some(false)));
    let m = h.secret("token", "token", &jira::token("full"));
    assert_eq!((m.get("result").text(), m.get("profile").text()), ("done", "work"));
    let p = &d.described(&[])[0];
    assert!(p.get("state").text() == "connected" && p.get("problem").is_null() && d.keys.of("work") == jira::token("full"), "{p:?}");
    assert!(d.written().contains("projects:"), "the rest of the profile is lost");
    for profile in ["", "nothing", "environment"] {
        let m = d.dialog(&["login-again"]).open(profile, &[]);
        is(&m, "result", "failed");
        is(m.get("error"), "code", "invalid_input");
    }
    // The same in the terminal: only the token is asked for.
    d.keys.set("work", "old");
    d.typed = vec![jira::token("full")];
    assert!(d.ok(&["login", "work"]).contains("Saved as the profile work.") && d.keys.of("work") == jira::token("full"));
}

/// Logs in twice through a host, and looks where the token arrives.
fn shown_and_used<S: Handler + Clone + 'static>(s: &Site<S>, tracker: &str, address: &str, account: &str, token: &str) {
    let d = Desk::new();
    let mut h = d.dialog(&["login"]);
    h.open("", &[]);
    h.answer("tracker", &[("tracker", tracker)]);
    let values = [("address", address), ("account", account)];
    let m = h.answer("address", if account.is_empty() { &values[..1] } else { &values });
    is(q(&m), "to", s.url());
    assert!(s.tokens().is_empty() && q(&m).get("description").text().starts_with(char::is_uppercase), "{m:?}");
    is(&h.secret("token", "token", token), "step", "name");
    assert_eq!(s.tokens(), [token.to_string()].into());
    h.answer("name", &[("name", "one")]);
    s.forget();
    let mut h = d.dialog(&["login-again"]);
    is(q(&h.open("one", &[])), "to", s.url());
    is(&h.secret("token", "token", token), "result", "done");
    assert_eq!(s.tokens(), [token.to_string()].into());
    s.forget();
}

/// The person decides by the address on the screen, so it must be the one that gets the token.
#[test]
fn the_shown_address_gets_the_token() {
    let (own, gateway) = (site(), site());
    let (tasks, board) = (Site::new(vikunja::Server::new()), Site::new(kanboard::Server::new()));
    shown_and_used(&own, "jira", &format!("{}/", own.url()), jira::EMAIL, &jira::token("full"));
    shown_and_used(&tasks, "vikunja", &format!("{}//", tasks.url()), "", &vikunja::token("vikunja"));
    shown_and_used(&board, "kanboard", &format!(" {}", board.url()), kanboard::user("kanboard"), kanboard::token("kanboard"));
    // A Jira token with scopes goes to the gateway and not to the site.
    let d = Desk::new();
    d.login("one", own.url(), &["--option", &format!("api-url={}", gateway.url())]);
    gateway.forget();
    let mut h = d.dialog(&["login-again"]);
    is(q(&h.open("one", &[])), "to", gateway.url());
    is(&h.secret("token", "token", &jira::token("full")), "result", "done");
    assert_eq!((gateway.tokens(), own.tokens()), ([jira::token("full")].into(), BTreeSet::new()));
}

#[test]
fn a_paused_login() {
    let (d, s) = (Desk::new(), site());
    let mut h = d.dialog(&["login"]);
    h.open("", &[]);
    h.answer("tracker", &[("tracker", "jira")]);
    h.answer("address", &[("address", s.url()), ("account", jira::EMAIL)]);
    h.secret("token", "token", &jira::token("full"));
    h.close();
    let m = h.next();
    is(&m, "result", "paused");
    let files = d.written();
    assert!(!files.contains(&jira::token("full")) && files.contains(s.url()));
    let mut h = d.dialog(&["login", "--resume", m.get("dialog").text()]);
    is(&h.open("", &[]), "step", "token");
    is(&h.secret("token", "token", &jira::token("full")), "step", "name");
    let m = h.answer("name", &[]);
    assert_eq!((m.get("result").text(), m.get("profile").text()), ("done", "jira"));
}

#[test]
fn describe() {
    let (mut d, s, tasks) = (Desk::new(), site(), Site::new(vikunja::Server::new()));
    let x = d.json(&["describe"]);
    is(&x, "name", "docket");
    is(x.get("icon"), "mimeType", "image/svg+xml");
    assert_eq!((x.get("kinds").list().len(), x.get("dialogs").list().len()), (crate::trackers::TRACKERS.len(), 2));
    for n in docket_core::ABILITIES {
        assert!(x.get("abilities").list().iter().any(|a| a.get("id").text() == n), "the ability {n} has no title");
    }
    d.login("work", s.url(), &[]);
    let (code, _, err) = d.run(&vikunja::token("vikunja"), &["login", "home", "--tracker", "vikunja", "--address", tasks.url(), "--with-token"]);
    assert_eq!(code, 0, "{err}");
    d.set("DOCKET_SITE", s.url());
    d.set("DOCKET_EMAIL", jira::EMAIL);
    d.set("DOCKET_TOKEN", "a-token-from-a-variable");
    let calls = s.calls();
    let of = |p: &[Value], key: &str| p.iter().map(|p| p.get(key).text().to_string()).collect::<Vec<_>>();
    let p = d.described(&[]);
    assert_eq!(s.calls(), calls, "describe sent a request");
    assert_eq!(of(&p, "name"), ["environment", "home", "work"]);
    assert_eq!(of(&p, "source"), ["environment", "saved", "saved"]);
    assert_eq!(of(&p, "state"), ["unknown", "connected", "connected"]);
    assert_eq!((p[0].get("default").bool(), p[1].get("default").bool(), p[1].get("account").text()), (Some(true), None, "ana"));
    assert!(!p[1].get("checked").text().is_empty());
    drop(tasks);
    assert_eq!(of(&d.described(&["--check"]), "state"), ["rejected", "unreachable", "connected"]);
    assert!(!d.written().contains("a-token-from-a-variable"));
    let calls = s.calls();
    d.described(&["--check", "--profile", "home"]);
    assert_eq!(s.calls(), calls, "another profile was checked");
    d.refused(Code::InvalidInput, "none with this name", &["describe", "--check", "--profile", "x"]);
    d.ok(&["logout", "home"]);
    assert_eq!(d.described(&[]).len(), 2);
}

#[test]
fn the_proposed_name() {
    let (d, s) = (Desk::new(), site());
    d.login("work", s.url(), &[]);
    d.login("example", s.url(), &[]);
    let e = d.env("", &Screen::default(), &Screen::default());
    for (tracker, address, account, want) in [
        ("jira", "https://demo.example.com", "a", "demo"),
        ("jira", "https://example.atlassian.net", "a", "jira"),
        ("jira", s.url(), jira::EMAIL, "example"), // the same login
        ("vikunja", "http://127.0.0.1:3456", "", "vikunja"),
        ("vikunja", "http://localhost:3456", "", "vikunja"),
        ("vikunja", "https://www.example.com", "", "vikunja"),
    ] {
        assert_eq!(crate::login::proposed_name(&e, tracker, address, account), want, "{address}");
    }
}
