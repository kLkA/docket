//! The program as a person or another program uses it.

mod confirm;
mod demo;
mod dialogs;
mod guide;
mod profiles;
mod tour;

use crate::call::{lock, run, Env, Input, Out};
use crate::keychain::Keychain;
use crate::work::App;
use docket_base::http::{serve, Handler, Response, Server, Wire};
use docket_base::json::{self, Value};
use docket_base::{static_token, Answer, Code, Ctx, Plan, PlanOptions, Result, Secret, Time, TokenSource};
use docket_jira::fake as jira;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::io::{Cursor, Write};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

/// A new folder for one test.
pub fn folder() -> PathBuf {
    let path = docket_base::files::real(&std::env::temp_dir()).unwrap().join(format!("docket-test-{}", docket_base::hash::random_text()));
    docket_base::files::make_folder(&path).unwrap();
    path
}

/// Writes a file with a mode.
fn write(path: &Path, text: &str, mode: u32) -> String {
    std::fs::write(path, text).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
    path.display().to_string()
}

/// Writes a small program.
pub fn script(path: &Path, text: &str) -> String {
    write(path, text, 0o700)
}

/// Keeps what the program writes.
#[derive(Clone, Default)]
struct Screen(Arc<Mutex<Vec<u8>>>);

impl Screen {
    fn text(&self) -> String {
        String::from_utf8(lock(&self.0).clone()).unwrap()
    }
}

impl Write for Screen {
    fn write(&mut self, raw: &[u8]) -> std::io::Result<usize> {
        lock(&self.0).write(raw)
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// The time of the plans in the documents.
fn noon() -> Time {
    Time::from_parts(2030, 1, 2, 12, 0, 0).unwrap()
}

/// No variable, a fixed time for plans, and a person who says yes.
fn env(input: &str, out: &Screen, err: &Screen) -> Env {
    Env {
        input: Input::new(Cursor::new(input.to_string())),
        out: Out::new(out.clone()),
        err: Out::new(err.clone()),
        var: Arc::new(|_| String::new()),
        confirm: Some(Arc::new(|_: &Ctx, _: &Plan| -> Result<Answer> { Ok(Answer::yes()) })),
        settings: Some(PathBuf::from("/no/settings")),
        plans: PlanOptions { now: Some(Arc::new(noon)), nonce: Some(Arc::new(|| "demo".into())), life: 0 },
        here: Some(Path::new(env!("CARGO_MANIFEST_DIR")).into()),
    }
}

/// The keychain of this computer is never used.
#[derive(Default)]
struct Memory(Mutex<BTreeMap<String, String>>);

impl Memory {
    fn of(&self, name: &str) -> String {
        lock(&self.0).get(name).cloned().unwrap_or_default()
    }
    fn set(&self, name: &str, token: &str) {
        lock(&self.0).insert(name.into(), token.into());
    }
    fn len(&self) -> usize {
        lock(&self.0).len()
    }
}

impl Keychain for Memory {
    fn put(&self, _: &Ctx, name: &str, token: &Secret) -> Result<()> {
        self.set(name, token.reveal());
        Ok(())
    }
    fn get(&self, name: &str) -> TokenSource {
        static_token(&self.of(name))
    }
    fn remove(&self, name: &str) -> Result<()> {
        lock(&self.0).remove(name);
        Ok(())
    }
}

fn app(keys: Arc<Memory>, typed: Vec<String>) -> App {
    let typed = Mutex::new(VecDeque::from(typed));
    App {
        keychain: keys,
        // The last text is typed again and again, and none at all is no terminal.
        secret: Arc::new(move |_, _| {
            let mut left = lock(&typed);
            Ok(if left.len() > 1 { left.pop_front() } else { left.front().cloned() })
        }),
    }
}

/// Runs the program with this environment.
fn call(app: &App, env: Env, args: &[&str]) -> i32 {
    run(app, &Ctx::background(), &args.iter().map(|a| a.to_string()).collect::<Vec<_>>(), env)
}

/// Runs the program without a home folder, with an own folder for its plans.
fn alone(args: &[&str]) -> (i32, String, String) {
    let (out, err) = (Screen::default(), Screen::default());
    let state = folder().display().to_string();
    let code = call(&app(Arc::default(), vec![]), env("from a pipe\n", &out, &err), &[&["--state-dir", &state], args].concat());
    (code, out.text(), err.text())
}

/// A computer for a test: a home folder, variables and a keychain.
struct Desk {
    vars: BTreeMap<String, String>,
    keys: Arc<Memory>,
    /// What the person types when the token is asked for.
    typed: Vec<String>,
    home: PathBuf,
    here: PathBuf,
}

impl Desk {
    fn new() -> Desk {
        let home = folder();
        Desk { vars: [("HOME".to_string(), home.display().to_string())].into(), keys: Arc::default(), typed: vec![], home, here: folder() }
    }

    fn set(&mut self, name: &str, value: &str) {
        self.vars.insert(name.into(), value.into());
    }

    /// The same computer in another folder.
    fn at(&self, here: PathBuf) -> Desk {
        Desk { vars: self.vars.clone(), keys: self.keys.clone(), typed: self.typed.clone(), home: self.home.clone(), here }
    }

    fn env(&self, input: &str, out: &Screen, err: &Screen) -> Env {
        let vars = self.vars.clone();
        Env { var: Arc::new(move |name| vars.get(name).cloned().unwrap_or_default()), here: Some(self.here.clone()), ..env(input, out, err) }
    }

    fn run(&self, input: &str, args: &[&str]) -> (i32, String, String) {
        let (out, err) = (Screen::default(), Screen::default());
        let code = call(&app(self.keys.clone(), self.typed.clone()), self.env(input, &out, &err), args);
        (code, out.text(), err.text())
    }

    #[track_caller]
    fn ok(&self, args: &[&str]) -> String {
        let (code, out, err) = self.run("", args);
        assert_eq!(code, 0, "{args:?}: {err}");
        out
    }

    #[track_caller]
    fn refused(&self, code: Code, text: &str, args: &[&str]) {
        let (exit, out, err) = self.run("", args);
        assert!(exit == code.exit() && err.contains(text), "{args:?}: exit {exit}, want {} with {text:?}\n{out}{err}", code.exit());
    }

    #[track_caller]
    fn json(&self, args: &[&str]) -> Value {
        json::parse(&self.ok(&[&["--json"], args].concat())).unwrap()
    }

    /// Makes a plan and gives its hash.
    #[track_caller]
    fn plan(&self, args: &[&str]) -> String {
        self.json(args).get("hash").text().to_string()
    }

    /// Logs in to a Jira with the token of the account `full`.
    #[track_caller]
    fn login(&self, name: &str, address: &str, more: &[&str]) {
        let args = [&["login", name, "--tracker", "jira", "--address", address, "--account", jira::EMAIL, "--with-token"], more].concat();
        let (code, _, err) = self.run(&(jira::token("full") + "\n"), &args);
        assert_eq!(code, 0, "{err}");
    }

    /// The text of every file in the home folder.
    fn written(&self) -> String {
        fn read(folder: &Path, out: &mut String) {
            for path in std::fs::read_dir(folder).unwrap().map(|f| f.unwrap().path()) {
                if path.is_dir() {
                    read(&path, out);
                } else {
                    *out += &format!("{}\n{}\n", path.display(), std::fs::read_to_string(&path).unwrap());
                }
            }
        }
        let mut out = String::new();
        read(&self.home, &mut out);
        out
    }
}

/// Notes the token of each request, and gives the request to a fake.
struct Watched {
    inner: Box<dyn Handler>,
    calls: Arc<Mutex<Vec<String>>>,
}

impl Handler for Watched {
    fn handle(&self, r: &Wire) -> Response {
        let token = r.basic().map_or_else(|| r.bearer().to_string(), |(_, token)| token);
        lock(&self.calls).push(token);
        self.inner.handle(r)
    }
}

/// A fake at an address of its own.
struct Site<S> {
    fake: S,
    server: Server,
    /// The token of each request.
    calls: Arc<Mutex<Vec<String>>>,
}

impl<S: Handler + Clone + 'static> Site<S> {
    fn new(fake: S) -> Site<S> {
        let calls: Arc<Mutex<Vec<String>>> = Arc::default();
        let server = serve(Arc::new(Watched { inner: Box::new(fake.clone()), calls: calls.clone() }));
        Site { fake, server, calls }
    }

    fn url(&self) -> &str {
        &self.server.url
    }

    fn calls(&self) -> usize {
        lock(&self.calls).len()
    }

    fn tokens(&self) -> BTreeSet<String> {
        lock(&self.calls).iter().filter(|t| !t.is_empty()).cloned().collect()
    }

    fn forget(&self) {
        lock(&self.calls).clear();
    }
}

fn site() -> Site<jira::Server> {
    Site::new(jira::Server::new())
}
