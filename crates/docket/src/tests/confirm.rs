use super::*;
use docket_base::text::HOUR;
use docket_base::{hash, Approval, Ledger, Store};
use ring::signature::{Ed25519KeyPair, KeyPair};
use std::os::unix::fs::symlink;

const NAME: &str = "settings.json";

/// One state folder and one settings folder. Nobody says yes but the settings.
struct Bench {
    state: PathBuf,
    settings: PathBuf,
}

impl Bench {
    fn new() -> Bench {
        Bench { state: folder(), settings: folder() }
    }

    fn at(&self, now: Time, input: &str, args: &[&str]) -> (i32, String) {
        let out = Screen::default();
        let mut e = env(input, &out, &out);
        (e.confirm, e.settings, e.plans) = (None, Some(self.settings.clone()), PlanOptions { now: Some(Arc::new(move || now)), ..PlanOptions::default() });
        let code = call(&app(Arc::default(), vec![]), e, &[&["--demo", "--state-dir", &self.state.display().to_string()], args].concat());
        (code, out.text())
    }

    fn run(&self, args: &[&str]) -> (i32, String) {
        self.at(noon(), "", args)
    }

    fn plan_at(&self, now: Time) -> Plan {
        let (code, out) = self.at(now, "", &["--json", "plan", "comment", "DEMO-1", "--text", "x"]);
        assert_eq!(code, 0, "{out}");
        Plan::from_json(&out).unwrap()
    }

    fn plan(&self) -> Plan {
        self.plan_at(noon())
    }

    fn settings(&self, text: &str) {
        write(&self.settings.join(NAME), text, 0o600);
    }

    fn program(&self, name: &str, text: &str) -> String {
        script(&self.settings.join(name), text)
    }

    #[track_caller]
    fn not_confirmed(&self, input: &str, args: &[&str], cause: &str) {
        let (code, out) = self.at(noon(), input, args);
        assert!(code == Code::NotConfirmed.exit() && out.contains(cause), "{args:?}: {code} {out}");
    }
}

/// The caller of the program must not choose who confirms.
#[test]
#[ignore = "runs apply"]
fn the_caller_cannot_name_the_confirmation() {
    let b = Bench::new();
    b.settings(&format!(r#"{{"program": "{}"}}"#, b.program("no", "#!/bin/sh\necho ask later; exit 1\n")));
    let p = b.plan();
    b.not_confirmed("", &["apply", &p.hash], "ask later");
    assert_eq!(b.run(&["apply", &p.hash, "--confirm-with", "/usr/bin/true"]).0, Code::InvalidInput.exit());
    b.settings(&format!(r#"{{"program": "{}"}}"#, b.program("ok", "#!/bin/sh\n")));
    let (code, out) = b.run(&["apply", &p.hash]);
    assert_eq!(code, 0, "{out}");
}

/// A script looks for its programs in PATH, so the caller could give it another one.
#[test]
#[ignore = "runs apply"]
fn the_program_does_not_get_the_variables_of_the_caller() {
    let b = Bench::new();
    let seen = folder().join("seen");
    b.settings(&format!(r#"{{"program": "{}"}}"#, b.program("confirm", &format!("#!/bin/sh\nenv >{}\nexit 1\n", seen.display()))));
    b.not_confirmed("", &["apply", &b.plan().hash], "");
    let text = std::fs::read_to_string(seen).unwrap();
    // The shell and the system add some of their own.
    let names: BTreeSet<&str> = text.lines().filter_map(|l| l.split('=').next()).filter(|n| !["PWD", "SHLVL", "_", "OLDPWD", "__CF_USER_TEXT_ENCODING"].contains(n)).collect();
    assert_eq!(names, ["HOME", "LOGNAME", "PATH", "USER"].into());
    assert!(text.contains("PATH=/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin\n") && text.contains("HOME=/"), "{text}");
}

/// Nothing falls back to another way when the settings are not good.
#[test]
#[ignore = "runs apply"]
fn settings_that_others_can_change() {
    const GOOD: &str = r#"{"program": "/bin/sh"}"#;
    let mode = |path: &Path, mode| std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
    type Prepare<'a> = &'a dyn Fn(&Bench);
    let cases: [(&str, &str, Prepare); 12] = [
        ("file for everybody", "others can write", &|b| _ = write(&b.settings.join(NAME), GOOD, 0o666)),
        ("file for the group", "others can write", &|b| _ = write(&b.settings.join(NAME), GOOD, 0o620)),
        ("open folder", "others can write", &|b| {
            b.settings(GOOD);
            mode(&b.settings, 0o777);
        }),
        ("link into an open folder", "others can write", &|b| {
            let open = folder();
            write(&open.join("x.json"), GOOD, 0o600);
            mode(&open, 0o777);
            symlink(open.join("x.json"), b.settings.join(NAME)).unwrap();
        }),
        ("broken link", "no such file", &|b| symlink("/no/such/file", b.settings.join(NAME)).unwrap()),
        ("folder", "not a regular file", &|b| std::fs::create_dir(b.settings.join(NAME)).unwrap()),
        ("open program", "others can write", &|b| {
            let program = b.program("ok", "#!/bin/sh\n");
            mode(Path::new(&program), 0o777);
            b.settings(&format!(r#"{{"program": "{program}"}}"#));
        }),
        ("program without a path", "full path", &|b| b.settings(r#"{"program": "true"}"#)),
        ("wrong key", "not valid", &|b| b.settings(r#"{"programm": "/bin/sh"}"#)),
        ("two values", "not valid", &|b| b.settings(&format!("{GOOD}{GOOD}"))),
        ("empty", "not valid", &|b| b.settings("")),
        ("an error in another profile", "full path", &|b| b.settings(r#"{"program": "/usr/bin/true", "profiles": {"lab": {"program": "yes"}}}"#)),
    ];
    for (name, cause, prepare) in cases {
        let b = Bench::new();
        let hash = b.plan().hash;
        prepare(&b);
        for args in [&["apply", &hash][..], &["apply", &hash, "--approval", "-"]] {
            let (code, out) = b.run(args);
            assert!(code == Code::NotConfirmed.exit() && out.contains(cause), "{name}: {code} {out}");
        }
    }
}

fn key() -> Ed25519KeyPair {
    let raw = Ed25519KeyPair::generate_pkcs8(&ring::rand::SystemRandom::new()).unwrap();
    Ed25519KeyPair::from_pkcs8(raw.as_ref()).unwrap()
}

fn sign(p: &Plan, key: &Ed25519KeyPair) -> String {
    let mut a = Approval { plan: p.hash.clone(), by: "ana".into(), at: noon(), expires: noon().add(HOUR), signature: vec![] };
    a.signature = key.sign(a.message().as_bytes()).as_ref().to_vec();
    a.to_json().encode()
}

#[test]
#[ignore = "runs apply"]
fn a_signed_approval() {
    let (ana, other, b) = (key(), key(), Bench::new());
    let (p, q) = (b.plan(), b.plan());
    let good = sign(&p, &ana);
    let apply = ["apply", &p.hash, "--approval", "-"];
    b.not_confirmed(&good, &apply, "holds no public key");
    let no = script(&folder().join("no.sh"), "#!/bin/sh\nexit 1\n");
    b.settings(&format!(r#"{{"program": "{no}", "approvers": {{"ana": "{}"}}}}"#, hash::to_base64(ana.public_key().as_ref())));
    for wrong in [&sign(&q, &ana), &sign(&p, &other), "yes", r#"{"yes": true}"#, ""] {
        b.not_confirmed(wrong, &apply, "");
    }
    // Without an approval the program that always says no is asked.
    b.not_confirmed("", &["apply", &p.hash], "");
    let file = write(&folder().join("approval.json"), &good, 0o600);
    let (code, out) = b.run(&["apply", &p.hash, "--approval", &file]);
    assert_eq!(code, 0, "{out}");
    assert_eq!(b.run(&["apply", &p.hash, "--approval", &file]).0, Code::AlreadyApplied.exit());
    b.settings(r#"{"approvers": {"ana": "YWJj"}}"#);
    b.not_confirmed(&sign(&q, &ana), &["apply", &q.hash, "--approval", "-"], "not an Ed25519 public key");
}

/// One person can answer for the work in the terminal and let a program answer for a test server.
#[test]
#[ignore = "runs apply"]
fn a_program_for_one_profile() {
    let (b, home, lab) = (Bench::new(), site(), site());
    let (yes, no) = (b.program("yes", "#!/bin/sh\n"), b.program("no", "#!/bin/sh\necho not here\nexit 1\n"));
    b.settings(&format!(r#"{{"program": "{no}", "profiles": {{"lab": {{"program": "{yes}"}}}}}}"#));
    let d = Desk::new();
    d.login("home", home.url(), &[]);
    d.login("lab", lab.url(), &[]);
    for (profile, want) in [("home", Code::NotConfirmed.exit()), ("lab", 0)] {
        let hash = d.plan(&["plan", "comment", "DEMO-1", "--text", "x", "--profile", profile]);
        let (out, err) = (Screen::default(), Screen::default());
        let e = Env { confirm: None, settings: Some(b.settings.clone()), ..d.env("", &out, &err) };
        assert_eq!(call(&app(d.keys.clone(), vec![]), e, &["apply", &hash]), want, "{}", err.text());
    }
    assert_eq!((home.fake.writes(), lab.fake.writes()), (0, 1));
}

#[test]
#[ignore = "runs apply"]
fn plans_and_discard() {
    let b = Bench::new();
    assert_eq!(b.run(&["plans"]), (0, "no plans\n".into()));
    let start = Time::now();
    let (first, second) = (b.plan_at(start), b.plan_at(start.add(HOUR / 6 * 5)));
    let later = start.add(HOUR / 6 * 7);
    let short = |p: &Plan| p.hash[..12].to_string();
    assert!(Store::new(&b.state).begin(&second.hash, second.expires).unwrap());
    let (_, out) = b.at(later, "", &["plans"]);
    let row = |p: &Plan, state: &str, age: &str| format!("{}  {state:<9}  made {age} ago  {}: {}\n", short(p), p.action, p.target);
    assert_eq!(out, row(&first, "too_old", "1h10m0s") + &row(&second, "started", "20m0s"));
    let (_, out) = b.at(later, "", &["plans", "--json"]);
    let all = json::parse(&out).unwrap();
    let all = all.get("plans").list();
    assert_eq!((all[0].get("age_seconds").int(), all[1].get("state").text()), (Some(4200), "started"));
    assert_eq!(b.run(&["discard", &short(&first)]), (0, format!("discarded: {}\n", first.hash)));
    assert_eq!(b.run(&["discard", &second.hash]).0, Code::OutcomeUnknown.exit());
    assert_eq!(b.run(&["discard", &second.hash, "--checked"]).0, 0);
    assert_eq!(b.run(&["plans"]).1, "no plans\n");
    let (code, out) = b.run(&["apply", &first.hash]);
    assert!(code == Code::PlanUnusable.exit() && out.contains("discarded"), "{out}");
}
