use super::*;
use crate::flags::{Flag, Kind, Values};
use crate::help;
use docket_base::text::HOUR;

/// Cuts a command line at spaces and keeps text in single or double quotes together.
fn split(line: &str) -> Vec<String> {
    let (mut out, mut open, mut word) = (vec![], None, None::<String>);
    for c in line.chars() {
        match (open, c) {
            (Some(mark), _) if c == mark => open = None,
            (None, '\'' | '"') => {
                open = Some(c);
                word.get_or_insert_with(String::new);
            }
            (None, ' ') => out.extend(word.take()),
            _ => word.get_or_insert_with(String::new).push(c),
        }
    }
    out.extend(word);
    out
}

#[test]
fn exit_status() {
    use Code::*;
    let file = concat!(env!("CARGO_MANIFEST_DIR"), "/Cargo.toml");
    let cases: [(Option<Code>, &[&str]); 18] = [
        (None, &["--demo", "check", "--project", "DEMO", "--need", "comment,move"]),
        (Some(MissingPermission), &["--demo=reader", "check", "--project", "DEMO", "--need", "move"]),
        (Some(NotVisibleOrNotFound), &["--demo", "check", "--project", "OTHER"]),
        (None, &["--demo", "plan", "comment", "DEMO-1", "--text-file", "-"]),
        (None, &["--demo", "plan", "set", "DEMO-1", "due_date=2030-02-01", "--add-label", "area-a", "--add-label", "area-b"]),
        (Some(InvalidInput), &["--demo", "find-person", "ben", "--one"]),
        (Some(InvalidInput), &["--demo", "plan", "create", "DEMO", "Task"]),
        (Some(InvalidInput), &["--demo", "--plan-life", "-1h", "plan", "comment", "DEMO-1", "--text", "a"]),
        (Some(NoAccess), &["--demo", "plan", "edit-comment", "DEMO-1", "100", "--text", "a"]),
        (Some(InvalidInput), &["--demo", "plan", "set", "DEMO-1"]),
        (Some(InvalidInput), &["--demo", "plan", "set", "DEMO-1", "due_date"]),
        (None, &["--demo", "plan", "attach", "DEMO-1", file]),
        (Some(InvalidInput), &["--demo", "plan", "attach", "DEMO-1", "."]),
        (None, &["--demo", "plans"]),
        (Some(InvalidInput), &["--demo", "--confirm-with", "/usr/bin/true", "plans"]),
        (Some(InvalidInput), &["check"]),
        (Some(InvalidInput), &["--demo", "project", "show"]),
        (Some(InvalidInput), &["version", "now"]),
    ];
    for (want, args) in cases {
        let (code, out, err) = alone(args);
        assert_eq!(code, want.map_or(0, Code::exit), "{args:?}\n{out}{err}");
    }
}

#[test]
#[ignore = "runs apply"]
fn an_unknown_plan() {
    assert_eq!(alone(&["--demo", "apply", "000000000000"]).0, Code::PlanUnusable.exit());
}

#[test]
fn the_demo_of_each_tracker() {
    for demo in ["--demo", "--demo=vikunja", "--demo=kanboard", "--demo=linear"] {
        for args in [&["project", "list"][..], &["check"]] {
            assert_eq!(alone(&[&[demo], args].concat()).0, 0, "{demo} {args:?}");
        }
    }
    let (code, _, err) = alone(&["--demo=linear", "fields"]);
    assert!(code == Code::ServiceRefused.exit() && err.contains("Linear has no custom fields"), "{err}");
    let (code, _, err) = alone(&["--demo=linear-busy", "check"]);
    assert!(code == Code::RateLimited.exit() && err.contains("too many calls"), "{err}");
    for (args, cause) in [(&["fields"][..], "has no custom fields"), (&["check", "--need", "changelog"], "Vikunja keeps no history of a task")] {
        let (code, _, err) = alone(&[&["--demo=vikunja"], args].concat());
        assert!(code == Code::ServiceRefused.exit() && err.contains(cause), "{err}");
    }
}

/// A workspace of Linear has its own address, and the API has one address for all. This test makes no request.
#[test]
fn the_login_of_linear() {
    let open = |permissions: &str| {
        let options = BTreeMap::from([("permissions".to_string(), permissions.to_string())]);
        let t = crate::trackers::named("linear").unwrap();
        (t.open)(crate::trackers::Settings { address: "https://linear.app/example".into(), token: Some(docket_base::no_token()), options, ..Default::default() })
    };
    for permissions in ["", "full", "read,issues:create"] {
        assert_eq!(open(permissions).ok().unwrap().service.endpoint(), "https://api.linear.app");
    }
    assert_eq!(open("read,everything").err().unwrap().code(), Some(Code::InvalidInput));
}

#[test]
fn each_action_has_json() {
    for args in [
        &["changelog", "DEMO-1", "--field", "status", "--field", "priority"][..],
        &["find-person", "ben"],
        &["find-person", "ben demo", "--one"],
        &["plan", "create", "DEMO", "Task", "title=a", "--label", "area-a"],
        &["plan", "assign", "DEMO-1", ""],
        &["plan", "link", "DEMO-1", "blocks", "DEMO-2"],
        &["plan", "edit-comment", "DEMO-1", "101", "--text-file", "-"],
    ] {
        let (code, out, err) = alone(&[&["--demo", "--json"], args].concat());
        assert!(code == 0 && json::parse(&out).is_ok_and(|v| v.is_object()), "{args:?}: {code} {err}");
        assert!(args[0] != "plan" || Plan::from_json(&out).is_ok());
    }
    let (code, _, err) = alone(&["--demo", "--json", "show", "nothing"]);
    assert_eq!((code, json::parse(&err).unwrap().get("code").text()), (2, "invalid_input"));
}

#[test]
fn a_trace_shows_no_text() {
    let (code, _, err) = alone(&["--demo", "--trace", "plan", "comment", "DEMO-1", "--text", "a private text"]);
    assert!(code == 0 && err.contains("trace: GET /rest/api/2/issue/DEMO-1?fields 200 "), "{err}");
    for private in ["private text", "demo-token", "Basic", "summary", "header row"] {
        assert!(!err.contains(private), "{private}: {err}");
    }
    let (_, out, err) = alone(&["--demo", "--trace", "--json", "show", "DEMO-1"]);
    assert!(err.starts_with(r#"{"trace":{"method":"GET","path":"/rest/api/2/"#) && !out.contains("trace"), "{err}");
}

#[test]
fn a_description_from_a_file() {
    let file = write(&folder().join("text.txt"), "First line\nx=y\n", 0o600);
    let description = |args: &[&str]| {
        let (code, out, err) = alone(&[&["--demo", "--json"], args].concat());
        assert_eq!(code, 0, "{err}");
        Plan::from_json(&out).unwrap().changes.into_iter().find(|c| c.field == "description").unwrap().to
    };
    assert_eq!(description(&["plan", "create", "DEMO", "Task", "title=A", "--description-file", &file]), "First line\nx=y");
    assert_eq!(description(&["plan", "set", "DEMO-2", "--description-file", &file]), "First line\nx=y");
    assert_eq!(description(&["plan", "set", "DEMO-2", "--description-file", "-"]), "from a pipe");
    let (code, _, err) = alone(&["--demo", "plan", "set", "DEMO-2", "description=x", "--description-file", &file]);
    assert!(code == 2 && err.contains("both a text and a file"), "{err}");
}

#[test]
#[ignore = "runs apply"]
fn only_reads() {
    let mut d = Desk::new();
    d.set("DOCKET_READ_ONLY", "1");
    d.ok(&["--demo", "search", "project = DEMO", "--field", "assignee"]);
    let hash = d.plan(&["--demo", "plan", "comment", "DEMO-1", "--text", "x"]);
    d.refused(Code::NotConfirmed, "DOCKET_READ_ONLY", &["--demo", "apply", &hash]);
    d.vars.remove("DOCKET_READ_ONLY");
    d.ok(&["--demo", "apply", &hash]);
}

#[test]
fn names_for_the_fields_of_a_site() {
    let (code, out, _) = alone(&["--demo", "fields", "--match", "review"]);
    assert!(code == 0 && out.contains("reviewer: {id: customfield_10010, type: person} # Reviewer\n") && !out.contains("testers"), "{out}");
    let (_, out, _) = alone(&["--demo", "--json", "fields"]);
    assert_eq!(json::parse(&out).unwrap().get("fields").list().len(), 4);
}

/// The installer calls it, so it needs no profile, no home folder and no keychain.
#[test]
fn version() {
    for args in [["version"], ["--version"]] {
        let (code, out, err) = alone(&args);
        assert!(code == 0 && err.is_empty() && out.starts_with(&format!("docket v{}, ", docket_core::VERSION)) && out.matches('\n').count() == 1, "{out}");
    }
    let v = json::parse(&alone(&["version", "--json"]).1).unwrap();
    // Without a command it prints the help.
    assert_eq!(alone(&[]), alone(&["--help"]));
    assert_eq!(alone(&[]).0, 0);
    assert!(["version", "rust", "os", "arch"].iter().all(|key| !v.get(key).text().is_empty()), "{v:?}");
}

#[test]
fn the_life_of_a_plan() {
    for (args, var, want) in [
        (&[][..], "", Some(HOUR)),
        (&["--plan-life", "8h"], "", Some(8 * HOUR)),
        (&[], "30m", Some(HOUR / 2)),
        (&["--plan-life", "2h"], "30m", Some(2 * HOUR)),
        (&["--plan-life", "soon"], "", None),
        (&[], "soon", None),
        (&[], "30", None),
        (&[], "1ms", None),
    ] {
        let mut d = Desk::new();
        d.set("DOCKET_PLAN_LIFE", var);
        let (code, out, err) = d.run("", &[&["--demo", "--json", "plan", "comment", "DEMO-1", "--text", "x"], args].concat());
        match want {
            Some(want) => {
                let p = Plan::from_json(&out).unwrap();
                assert_eq!(p.expires.since(p.created), want, "{args:?} {var}");
            }
            None => assert_eq!(code, 2, "{args:?} {var}: {err}"),
        }
    }
}

/// The limit is for the calls to the service. A person can take longer.
#[test]
#[ignore = "runs apply"]
fn the_timeout_does_not_count_the_question() {
    let d = Desk::new();
    let hash = d.plan(&["--demo", "plan", "comment", "DEMO-1", "--text", "x"]);
    let (out, err) = (Screen::default(), Screen::default());
    let mut e = d.env("", &out, &err);
    e.confirm = Some(Arc::new(|ctx: &Ctx, _: &Plan| -> Result<Answer> {
        std::thread::sleep(std::time::Duration::from_millis(1500));
        assert!(ctx.end().is_none());
        Ok(Answer::yes())
    }));
    assert_eq!(call(&app(d.keys.clone(), vec![]), e, &["--demo", "--timeout", "1s", "apply", &hash]), 0, "{}", err.text());
}

#[test]
fn a_full_disk() {
    struct Full;
    impl Write for Full {
        fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
            Err(std::io::Error::from_raw_os_error(28)) // the number of "no space left"
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let run = |args: &[&str]| {
        let err = Screen::default();
        (call(&app(Arc::default(), vec![]), Env { out: Out::new(Full), ..env("", &err, &err) }, args), err.text())
    };
    assert_eq!(run(&["version"]), (1, "docket: no space left on device\n".into()));
    let (code, err) = run(&["version", "--json"]);
    let r = json::parse(&err).unwrap();
    assert_eq!((code, r.get("code").text(), r.get("cause").text()), (1, "internal", "no space left on device"));
}

#[test]
fn help_in_every_form() {
    let out = |line: &str| alone(&split(line).iter().map(String::as_str).collect::<Vec<_>>()).1;
    let show = out("show --help");
    assert!(show.starts_with("usage: docket show <key> [flags]\n\nread an issue") && show.contains("\nexamples:\n  docket show DEMO-1\n"), "{show}");
    for line in ["show -h", "help show", "--help show", "show 1 2 3 --help", "help show --json"] {
        assert_eq!(out(line), show, "{line}");
    }
    let plan = out("plan");
    assert!(plan.contains("plan move <key>") && !plan.contains("changelog"));
    for line in ["plan --help", "help plan", "plan --json"] {
        assert_eq!(out(line), plan, "{line}");
    }
    assert!(out("plan --help move").starts_with("usage: docket plan move <key>"));
    for (args, next) in [
        (&["nothing"][..], "see docket --help"),
        (&["nothing", "--help"], "see docket --help"),
        (&["plan", "nothing"], "see docket plan --help"),
        (&["show"], "see docket show --help"),
        (&["show", "1", "--fast"], "see docket show --help"),
    ] {
        let (code, out, err) = alone(args);
        assert!(code == 2 && out.is_empty() && err.contains(&format!("next:    {next}\n")), "{args:?}: {err}");
    }
}

/// The examples of the help are commands that the program takes.
#[test]
fn every_command_explains_itself() {
    for c in help::commands() {
        let name: Vec<&str> = c.name.split(' ').collect();
        let (code, text, err) = alone(&[&name[..], &["--help"]].concat());
        assert!(code == 0 && err.is_empty(), "{}: {err}", c.name);
        let mut flags = c.own_flags();
        for f in &flags {
            assert!(!f.usage.is_empty() && text.contains(&format!("\n  --{} ", f.name)), "{} --{}", c.name, f.name);
        }
        assert!(!c.example.is_empty() || c.count.0 == 0, "{} has no example", c.name);
        flags.push(Flag::new("json", Kind::Bool, ""));
        for line in c.example.lines() {
            let rest = Values::default().parse(&flags, &split(line)).unwrap();
            assert!((c.count.0..=c.count.1).contains(&rest.len()), "{} {line}", c.name);
        }
    }
}

const BASH: &str = r#"source "$1"; shift
COMP_WORDS=("$@"); COMP_CWORD=$(($# - 1))
_docket
[[ ${#COMPREPLY[@]} -eq 0 ]] || printf '%s\n' "${COMPREPLY[@]}""#;

/// The functions of the completion system print their words here, so no terminal is needed.
const ZSH: &str = r#"compdef() { function=$1 }
_describe() { [[ $1 == -o ]] && shift; local item; for item in "${(@P)2}"; do item=${item%%:*}; [[ $item == ${words[CURRENT]}* ]] && print -r -- $item; done }
_files() { local file; for file in ${words[CURRENT]}*(N); do print -r -- $file; done }
_message() { }
source "$1"; shift
words=("$@"); CURRENT=$#
$function; true"#;

const FISH: &str = r"source $argv[1]; complete -C (string join ' ' -- $argv[2..-1]) | string split -f1 \t; true";

/// Asks the real shells. One that is not installed is skipped, and with REQUIRE_SHELLS=1, as in CI, it is a failure.
#[test]
fn completion_in_each_shell() {
    let script = folder().join("script");
    for (shell, options) in [("bash", &["--noprofile", "--norc", "-c", BASH, "bash"][..]), ("zsh", &["-f", "-c", ZSH, "zsh"]), ("fish", &["--no-config", "-c", FISH])] {
        std::fs::write(&script, alone(&["completion", shell]).1).unwrap();
        for (line, want) in [("pl", "plan plans"), ("plan st", "status-add status-rename"), ("show --com", "--comments"), ("--demo log --f", "--failed"), ("completion ", "bash fish zsh")] {
            let words = ["docket"].into_iter().chain(line.split(' '));
            let done = match std::process::Command::new(shell).args(options).arg(&script).args(words).output() {
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                    assert!(std::env::var_os("REQUIRE_SHELLS").is_none_or(|v| v.is_empty()), "{shell} is missing");
                    break;
                }
                done => done.unwrap(),
            };
            let (out, err) = (String::from_utf8(done.stdout).unwrap(), String::from_utf8_lossy(&done.stderr));
            // fish 4 also offers words that only hold the typed letters in their order, such as --plan-life for --f.
            let typed = line.rsplit(' ').next().unwrap();
            let mut got: Vec<&str> = out.lines().filter(|word| shell != "fish" || word.starts_with(typed)).collect();
            got.sort_unstable();
            assert!(got.join(" ") == want && err.is_empty(), "{shell} {line:?}: {got:?} {err}");
        }
    }
    assert_eq!(alone(&["completion", "tcsh"]).0, 2);
}
