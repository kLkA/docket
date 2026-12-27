use super::*;
use crate::profiles::FOLDER_FILE;
use docket_kanboard::fake as kanboard;
use docket_vikunja::fake as vikunja;

fn count(text: &str, part: &str) -> usize {
    text.matches(part).count()
}

#[test]
fn login_asks() {
    let (mut d, s) = (Desk::new(), site());
    d.typed = vec![jira::token("full")];
    let (code, out, err) = d.run(&format!("jira\n{}/\n{}\n\n", s.url(), jira::EMAIL), &["login"]);
    assert_eq!(code, 0, "{err}");
    assert!(out.contains("Ana Demo") && out.contains("Saved as the profile jira. The token is in the keychain. It is the default profile.\n"), "{out}");
    assert!(!(out + &err).contains("demo-token"));
    let file = d.home.join(".config/docket/profiles.yaml");
    let raw = std::fs::read_to_string(&file).unwrap();
    assert!(!raw.contains("demo-token") && raw.contains(&format!("address: {}\n", s.url())), "{raw}");
    assert_eq!(std::fs::metadata(&file).unwrap().permissions().mode() & 0o777, 0o600);
    assert!(d.ok(&["show", "DEMO-1"]).contains("no header row"));
}

#[test]
fn login_saves_only_what_works() {
    let (d, s) = (Desk::new(), site());
    let login = ["login", "home", "--tracker", "jira", "--address", s.url(), "--account", jira::EMAIL];
    let expired = jira::token("expired");
    let cases: [(&str, Code, &[&str]); 7] = [
        (&expired, Code::TokenRejected, &["--with-token"]),
        ("", Code::InvalidInput, &[]), // no terminal
        ("", Code::TokenMissing, &["--with-token"]),
        ("", Code::TokenMissing, &["--token-command", "exit 1"]),
        ("x", Code::InvalidInput, &["--with-token", "--token-command", "echo x"]),
        ("x", Code::InvalidInput, &["--with-token", "--option", "board=1"]),
        ("x", Code::InvalidInput, &["--with-token", "--project", "../x"]),
    ];
    for (input, want, more) in cases {
        let (code, _, err) = d.run(input, &[&login, more].concat());
        assert!(code == want.exit() && !err.contains(&expired), "{more:?}: {code} {err}");
    }
    d.refused(Code::InvalidInput, "cannot be the name", &["login", "environment", "--tracker", "jira"]);
    d.refused(Code::InvalidInput, "\"x\" is not one of the answers", &["login", "--tracker", "x"]);
    assert!(!d.home.join(".config").exists() && d.keys.len() == 0, "something was saved");
    d.login("home", s.url(), &[]);
    d.refused(Code::Conflict, "docket logout home", &["login", "home", "--tracker", "jira", "--address", "https://other.example", "--account", "x"]);
}

#[test]
fn a_token_command() {
    let (d, s) = (Desk::new(), site());
    let command = format!("echo {}", jira::token("full"));
    d.ok(&["login", "home", "--tracker", "jira", "--address", s.url(), "--account", jira::EMAIL, "--token-command", &command]);
    assert_eq!(d.keys.len(), 0);
    d.ok(&["show", "DEMO-1"]);
}

#[test]
fn the_order_of_the_profiles() {
    let (mut d, s) = (Desk::new(), site());
    for n in ["flag", "variable", "folder", "standard"] {
        d.login(n, s.url(), &[]);
    }
    d.ok(&["switch", "standard"]);
    write(&d.here.join(FOLDER_FILE), "profile: folder\n", 0o600);
    d.here = d.here.join("a/b");
    std::fs::create_dir_all(&d.here).unwrap();
    d.set("DOCKET_PROFILE", "variable");
    d.set("DOCKET_SITE", s.url());
    d.set("DOCKET_TOKEN", &jira::token("full"));
    let used = |d: &Desk, more: &[&str], want: &str| {
        let hash = d.plan(&[&["plan", "comment", "DEMO-1", "--text", want], more].concat());
        assert!(d.home.join(".local/state/docket/profiles").join(want).join(format!("{hash}.plan.json")).exists(), "{want}");
    };
    used(&d, &["--profile", "flag"], "flag");
    used(&d, &[], "variable");
    d.vars.remove("DOCKET_PROFILE");
    used(&d, &[], "folder");
    d.here = folder();
    d.refused(Code::InvalidInput, "DEMO-1 can belong to each of these profiles: environment, flag, folder, standard, variable", &["plan", "comment", "DEMO-1", "--text", "x"]);
    let out = d.ok(&["status"]);
    assert!(out.contains(&format!("* environment: jira at {}", s.url())) && out.contains("in use here, because of the variable DOCKET_SITE"), "{out}");
    d.vars.remove("DOCKET_SITE");
    assert!(d.ok(&["status"]).contains("in use here, because of the default profile"));
    d.refused(Code::InvalidInput, "there is none with this name here", &["show", "DEMO-1", "--profile", "nothing"]);
}

#[test]
fn a_write_is_never_a_guess() {
    let (d, s) = (Desk::new(), site());
    d.login("work", s.url(), &["--project", "WORK"]);
    d.login("home", s.url(), &["--project", "DEMO"]);
    // Only one of them has the project, so the default one does not count.
    d.plan(&["plan", "comment", "DEMO-1", "--text", "x"]);
    d.refused(Code::InvalidInput, "OTHER-1 fits none of the profiles home, work", &["show", "OTHER-1"]);
    d.refused(Code::InvalidInput, "OTHER fits none of the profiles", &["plan", "create", "OTHER", "Task", "title=x"]);
    d.login("third", s.url(), &[]);
    d.refused(Code::InvalidInput, "DEMO-1 can belong to each of these profiles: home, third", &["plan", "comment", "DEMO-1", "--text", "x"]);
    d.ok(&["switch", "third"]);
    d.ok(&["show", "DEMO-1"]); // a read uses the default one
    d.ok(&["logout", "third"]);
    d.refused(Code::InvalidInput, "no default one", &["check"]);
}

#[test]
#[ignore = "runs apply"]
fn a_plan_stays_in_its_profile() {
    for shared in [false, true] {
        let (d, home, work) = (Desk::new(), site(), site());
        d.login("home", home.url(), &[]);
        d.login("work", work.url(), &[]);
        let state = folder().display().to_string();
        let dir: &[&str] = if shared { &["--state-dir", &state] } else { &[] };
        let hash = d.plan(&[dir, &["plan", "comment", "DEMO-1", "--text", "x", "--profile", "work"]].concat());
        d.refused(Code::PlanUnusable, "the plan belongs to the profile work", &[dir, &["apply", &hash, "--profile", "home"]].concat());
        assert_eq!(home.fake.writes() + work.fake.writes(), 0);
        // The hash names the profile of the plan, so a person does not have to.
        d.ok(&["switch", "home"]);
        d.ok(&[dir, &["apply", &hash]].concat());
        assert_eq!((home.fake.writes(), work.fake.writes()), (0, 1));
    }
}

#[test]
fn a_token_goes_to_one_address() {
    let (mut d, home, work) = (Desk::new(), site(), site());
    d.login("home", home.url(), &[]);
    d.set("DOCKET_SITE", work.url());
    d.set("DOCKET_EMAIL", jira::EMAIL);
    d.set("DOCKET_TOKEN", "a-token-from-a-variable");
    d.ok(&["show", "DEMO-1", "--profile", "home"]);
    d.refused(Code::TokenRejected, "", &["show", "DEMO-1", "--profile", "environment"]);
    assert_eq!((home.tokens(), work.tokens()), ([jira::token("full")].into(), ["a-token-from-a-variable".to_string()].into()));
}

#[test]
#[ignore = "runs apply"]
fn the_variables_work_alone() {
    let (mut d, s, dir) = (Desk::new(), site(), folder());
    d.set("DOCKET_SITE", s.url());
    d.set("DOCKET_EMAIL", jira::EMAIL);
    d.set("DOCKET_TOKEN_COMMAND", &format!("echo {}", jira::token("full")));
    d.set("DOCKET_RULES", &write(&dir.join("rules.yaml"), jira::RULES, 0o600));
    d.refused(Code::InvalidInput, "has none with this name here", &["show", "DEMO-1"]); // the rules name a field of the other file
    d.set("DOCKET_FIELDS", &write(&dir.join("fields.yaml"), jira::FIELDS, 0o600));
    let hash = d.plan(&["plan", "comment", "DEMO-1", "--text", "x"]);
    assert!(d.home.join(format!(".local/state/docket/{hash}.plan.json")).exists());
    assert!(!d.ok(&["plans"]).contains("profile"));
    d.ok(&["apply", &hash]);
}

#[test]
fn the_file_of_the_folder_only_names() {
    let (d, s) = (Desk::new(), site());
    d.login("home", s.url(), &[]);
    let calls = s.calls();
    let file = d.here.join(FOLDER_FILE);
    for bad in ["address: https://bad.example", "token_command: touch x", "profile: home\nrules: x"] {
        write(&file, bad, 0o600);
        d.refused(Code::InvalidInput, "it can have only the keys profile and project", &["show", "DEMO-1"]);
    }
    assert_eq!(s.calls(), calls, "a request was sent");
    write(&file, "profile: home\nproject: DEMO\n", 0o600);
    assert!(!d.ok(&["check"]).contains("partly"), "the project of the folder was not used");
    // A repository is a border: a file above it does not count.
    let repo = d.here.join("repo");
    std::fs::create_dir_all(repo.join(".git")).unwrap();
    assert!(d.at(repo).ok(&["check"]).contains("partly"));
}

#[test]
fn the_rules_of_a_profile() {
    let (d, home, work) = (Desk::new(), site(), site());
    write(&d.here.join("rules.yaml"), "projects: {OTHER: {}}\n", 0o600);
    d.login("home", home.url(), &["--rules", "rules.yaml"]);
    d.login("work", work.url(), &[]);
    let d = d.at(folder());
    d.refused(Code::RuleViolation, "", &["plan", "comment", "DEMO-1", "--text", "x", "--profile", "home"]);
    d.plan(&["plan", "comment", "DEMO-1", "--text", "x", "--profile", "work"]);
}

#[test]
fn status_and_logout() {
    let (d, s) = (Desk::new(), site());
    assert_eq!(d.ok(&["status"]), "no profiles; make one with: docket login\n");
    d.login("home", s.url(), &[]);
    d.login("old", s.url(), &[]);
    d.keys.set("old", &jira::token("expired"));
    let got = d.json(&["status"]);
    let [home, old] = got.get("profiles").list() else { panic!("{got:?}") };
    assert_eq!((home.get("works").bool(), home.get("account").text(), home.get("default").bool()), (Some(true), "Ana Demo (acc-ana)", Some(true)));
    assert!(!home.get("here").text().is_empty() && old.get("here").is_null());
    assert_eq!((old.get("works").bool(), old.get("code").text()), (Some(false), "token_rejected"));
    assert!(d.ok(&["logout", "home"]).contains("its token still works") && d.keys.of("home").is_empty());
    d.refused(Code::InvalidInput, "no saved profile home", &["logout", "home"]);
    d.refused(Code::InvalidInput, "use one of: old", &["switch", "home"]);
}

#[test]
#[ignore = "runs apply"]
fn two_trackers_with_the_same_key() {
    let d = Desk::new();
    let (tasks, board) = (Site::new(vikunja::Server::new()), Site::new(kanboard::Server::new()));
    for (name, token, args) in [
        ("home", vikunja::token("vikunja"), &["--tracker", "vikunja", "--address", tasks.url()][..]),
        ("board", kanboard::token("kanboard").to_string(), &["--tracker", "kanboard", "--address", board.url(), "--account", "ana"]),
    ] {
        let (code, out, err) = d.run(&token, &[&["login", name, "--with-token"], args].concat());
        assert!(code == 0 && !out.contains(&token), "{out}{err}");
    }
    assert!(d.ok(&["show", "GARDEN-1", "--profile", "home"]).contains("The hose leaks"));
    d.refused(Code::NotVisibleOrNotFound, "GARDEN-1 does not exist", &["show", "GARDEN-1", "--profile", "board"]);
    d.refused(Code::InvalidInput, "can belong to each of these profiles: board, home", &["plan", "comment", "GARDEN-1", "--text", "x"]);
    for (name, key) in [("home", "GARDEN-1"), ("board", "GARDEN-31")] {
        // The folder of each project names its profile, so nobody has to think of it.
        let d = d.at(folder());
        write(&d.here.join(FOLDER_FILE), &format!("profile: {name}\nproject: GARDEN\n"), 0o600);
        d.ok(&["apply", &d.plan(&["plan", "move", key, "In Review"])]);
        assert!(d.ok(&["show", key]).contains("status In Review"));
        d.ok(&["apply", &d.plan(&["plan", "create", "GARDEN", "title=Water the roses"])]);
        d.ok(&["project", "show"]);
    }
    assert_eq!((tasks.fake.writes(), board.fake.writes()), (2, 2));
}

#[test]
fn a_paste_with_more() {
    let good = jira::token("full");
    let cases = [vec![format!("{good}\n")], vec![format!(" {good} ")], vec![format!("\x1b[200~{good}\x1b[201~")], vec!["wrong-token-here".into(), good.clone()], vec![" ".into(), good.clone()]];
    for typed in cases {
        let (mut d, s) = (Desk::new(), site());
        d.typed = typed.clone();
        let (code, _, err) = d.run(&format!("jira\n {}// \n{}\r\n\n", s.url(), jira::EMAIL), &["login"]);
        assert!(code == 0 && d.keys.of("jira") == good, "{typed:?}: {code} {err}");
        assert_eq!(count(&err, "Try again."), typed.len() - 1, "{typed:?}: {err}");
    }
    let (mut d, s) = (Desk::new(), site());
    d.typed = vec!["wrong-token-here".into()];
    let (code, _, err) = d.run(&format!("jira\n{}\n{}\n", s.url(), jira::EMAIL), &["login"]);
    assert!(code == Code::TokenRejected.exit() && count(&err, "Try again.") == 2, "{code} {err}");
}

#[test]
fn the_profiles_of_the_first_version() {
    let (d, s) = (Desk::new(), site());
    let dir = d.home.join(".config/docket");
    std::fs::create_dir_all(&dir).unwrap();
    let old = format!("default: home\nconnections:\n    home:\n        tracker: jira\n        address: {}\n        account: {}\n", s.url(), jira::EMAIL);
    write(&dir.join("connections.yaml"), &old, 0o600);
    d.keys.set("home", &jira::token("full"));
    let (code, out, err) = d.run("", &["show", "DEMO-1"]);
    assert!(code == 0 && out.contains("no header row") && count(&err, "\n") == 1 && err.contains("took over the profiles home"), "{code} {out}{err}");
    assert_eq!(d.run("", &["show", "DEMO-1"]).2, "");
}

/// Two Jiras have the same project, and two programs work with them at the same time.
#[test]
#[ignore = "runs apply"]
fn two_profiles_at_the_same_time() {
    let (d, home, work) = (Desk::new(), site(), site());
    write(&d.here.join("rules.yaml"), "projects: {DEMO: {fixed: [priority]}}\n", 0o600);
    d.login("home", home.url(), &["--rules", "rules.yaml"]);
    d.login("work", work.url(), &[]);
    std::thread::scope(|scope| {
        for name in ["home", "work"] {
            let d = &d;
            scope.spawn(move || {
                for n in 0..5 {
                    d.ok(&["apply", &d.plan(&["plan", "comment", "DEMO-1", "--text", &format!("{name} {n}"), "--profile", name])]);
                }
            });
        }
    });
    for (name, s) in [("home", &home), ("work", &work)] {
        let out = d.ok(&["show", "DEMO-1", "--comments", "--profile", name]);
        assert!(s.fake.writes() == 5 && count(&out, &format!("\n{name} ")) == 5, "{name}: {out}");
    }
    d.refused(Code::RuleViolation, "", &["plan", "set", "DEMO-1", "priority=Low", "--profile", "home"]);
    d.plan(&["plan", "set", "DEMO-1", "priority=Low", "--profile", "work"]);
    let log = d.json(&["log", "--limit", "100"]);
    let mut of = BTreeMap::new();
    for e in log.get("entries").list() {
        let (run, profile) = (e.get("run").text(), e.get("profile").text());
        match e.get("kind").text() {
            "begin" => _ = of.insert(run, profile),
            "end" if e.get("command").text() == "plan comment" => assert_eq!(of[run], profile),
            _ => {}
        }
    }
    assert!(of.len() > 20);
}

/// A script with DOCKET_SITE goes on using it, also when a person makes a default profile on the same computer.
#[test]
#[ignore = "runs apply"]
fn the_variables_win_over_the_default_profile() {
    let (mut d, own, script) = (Desk::new(), site(), site());
    d.login("home", own.url(), &[]);
    let calls = own.calls();
    d.set("DOCKET_SITE", script.url());
    d.set("DOCKET_EMAIL", jira::EMAIL);
    d.set("DOCKET_TOKEN", &jira::token("full"));
    d.ok(&["show", "DEMO-1"]);
    d.ok(&["search", "project = DEMO"]);
    d.ok(&["check"]);
    assert!(script.calls() > 0);
    // A write needs a name now, because the key fits both.
    d.refused(Code::InvalidInput, "environment, home", &["plan", "comment", "DEMO-1", "--text", "x"]);
    d.set("DOCKET_PROFILE", "environment");
    d.ok(&["apply", &d.plan(&["plan", "comment", "DEMO-1", "--text", "x"])]);
    assert_eq!((own.calls(), script.fake.writes()), (calls, 1), "the default profile was used");
}

#[test]
#[ignore = "runs apply"]
fn the_log() {
    let (d, s) = (Desk::new(), site());
    d.login("home", s.url(), &[]);
    const CANARY: &str = "canary-text-1234";
    d.ok(&["search", &format!("project = DEMO AND text ~ {CANARY}")]);
    let hash = d.plan(&["plan", "comment", "DEMO-1", "--text", CANARY]);
    d.ok(&["apply", &hash]);
    d.ok(&["apply", &d.plan(&["plan", "set", "DEMO-1", &format!("title={CANARY}"), "--add-label", CANARY])]);
    d.refused(Code::InvalidInput, "", &["plan", "set", "DEMO-1", &format!("{CANARY}=x")]);
    d.refused(Code::NotVisibleOrNotFound, "", &["show", "DEMO-99"]);
    let file = d.home.join(".local/state/docket/log/docket.log");
    let raw = std::fs::read_to_string(&file).unwrap();
    for bad in [CANARY, &jira::token("full"), "Basic", "header row"] {
        assert!(!raw.contains(bad), "the log has {bad:?}");
    }
    assert_eq!(std::fs::metadata(&file).unwrap().permissions().mode() & 0o777, 0o600);
    let out = d.ok(&["log", "--failed"]);
    assert!(count(&out, "refused: ") == 2 && out.contains("home  show DEMO-99  refused: not_visible_or_not_found (status 404)"), "{out}");
    assert!(out.contains("    GET /rest/api/2/issue/DEMO-99?fields 404"), "{out}");
    let out = d.ok(&["log", "--plan", &hash]);
    assert!(out.contains("add_comment DEMO-1") && count(&out, &format!("plan {}", &hash[..12])) == 2 && out.contains("POST /rest/api/2/issue/DEMO-1/comment 201"), "{out}");
    // A log that cannot be written stops nothing.
    let folder = file.parent().unwrap();
    std::fs::rename(folder, folder.with_file_name("old-log")).unwrap();
    std::fs::write(folder, "").unwrap();
    d.ok(&["show", "DEMO-1"]);
}
