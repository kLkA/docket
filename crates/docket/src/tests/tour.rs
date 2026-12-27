use super::*;
use docket_kanboard::fake as kanboard;
use docket_vikunja::fake as vikunja;
use std::process::{Command, Stdio};

/// The test program is docket itself when it gets the folder of the settings. The tour runs it this way.
#[test]
fn as_program() {
    let Ok(settings) = std::env::var("DOCKET_TEST_SETTINGS") else { return };
    let keys = Arc::new(Memory::default());
    keys.set("tour", &std::env::var("DOCKET_TEST_TOKEN").unwrap());
    let raw = std::env::var("DOCKET_TEST_ARGS").unwrap();
    let args: Vec<&str> = raw.strip_suffix('\x1f').unwrap_or("").split('\x1f').collect();
    let e = Env { settings: Some(settings.into()), ..Env::of_process() };
    println!(); // ends the line that the test program has begun
    std::process::exit(call(&app(keys, vec![]), e, &args));
}

/// Calls the test above, and takes away what the test program says before it.
const DOCKET: &str = r#"#!/bin/sh
out=$(mktemp)
DOCKET_TEST_ARGS=$(printf '%s\037' "$@") "$DOCKET_TEST_PROGRAM" --exact tests::tour::as_program --nocapture --test-threads=1 >"$out"
code=$?
sed 1,3d "$out"
rm "$out"
exit $code
"#;

/// Runs the script of the examples: a project, issues, comments, labels, a link, a file, moves and refusals. Each write is a plan, and the
/// program of the settings file confirms it.
fn tour<S: Handler + Clone + 'static>(tracker: &str, account: &str, token: &str, site: Site<S>) {
    let examples = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/tour");
    let (home, settings, bin) = (folder(), folder(), folder());
    let confirm = std::fs::read_to_string(examples.join("confirm.sh")).unwrap().replacen("project=DOCKETDEMO", "project=GARDEN", 1);
    let confirm = script(&settings.join("confirm.sh"), &confirm);
    // Every other profile gets a no, so the tour also shows that docket names its profile.
    let no = script(&settings.join("no.sh"), "#!/bin/sh\nexit 1\n");
    write(&settings.join("settings.json"), &format!(r#"{{"program": "{no}", "profiles": {{"tour": {{"program": "{confirm}"}}}}}}"#), 0o600);
    let docket = script(&bin.join("docket"), DOCKET);
    let run = |input: &str, program: &str, args: &[&str]| {
        let mut child = Command::new("/bin/sh")
            .args(["-c", "exec \"$0\" \"$@\" 2>&1", program])
            .args(args)
            .env_clear()
            .env("HOME", &home)
            .env("PATH", "/usr/bin:/bin")
            .env("DOCKET", &docket)
            .env("DOCKET_TEST_PROGRAM", std::env::current_exe().unwrap())
            .env("DOCKET_TEST_SETTINGS", &settings)
            .env("DOCKET_TEST_TOKEN", token)
            .current_dir(&home)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        child.stdin.take().unwrap().write_all(input.as_bytes()).unwrap();
        let out = child.wait_with_output().unwrap();
        let text = String::from_utf8(out.stdout).unwrap();
        assert!(!text.contains(token), "the output shows the token");
        assert!(out.status.success(), "{program}: {text}");
        text
    };
    let mut login = vec!["login", "tour", "--tracker", tracker, "--address", site.url(), "--with-token"];
    if !account.is_empty() {
        login.extend(["--account", account]);
    }
    run(token, &docket, &login);
    let out = run("", "/bin/sh", &[&examples.join("tour.sh").display().to_string(), "tour", "GARDEN"]);
    for want in [
        "refused: rule_violation",
        "refused: service_refused",
        "refused: already_applied",
        "refused: invalid_input",
        "The tour is over: project GARDEN",
        "rooms.csv",
        "Choose the colours for warm and cold",
    ] {
        assert!(out.contains(want), "no {want:?} in\n{out}");
    }
    assert!(!out.contains("  different: ") && !out.contains("  note: "), "{out}");
}

#[test]
#[ignore = "runs apply"]
fn a_tour_in_vikunja() {
    tour("vikunja", "", &vikunja::token("vikunja"), Site::new(vikunja::Server::new()));
}

#[test]
#[ignore = "runs apply"]
fn a_tour_in_kanboard() {
    tour("kanboard", kanboard::user("kanboard"), kanboard::token("kanboard"), Site::new(kanboard::Server::new()));
}
