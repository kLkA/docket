//! The commands for profiles, and the login. The same steps serve the terminal (docket login) and a host program (docket dialog).

use crate::call::{lock, Command, Out, Output};
use crate::commands::show;
use crate::flags::Kind;
use crate::profiles::{free_name, list, Book, Chosen, Profile, Target, ENVIRONMENT};
use crate::trackers::{self, Settings, Tracker, TRACKERS};
use crate::work::Work;
use docket_base::describe::{self, State, CONTRACT};
use docket_base::dialog::{self, Answers, Dialog, Fault, Question, Step};
use docket_base::json::{self, record, some, some_true, Value};
use docket_base::text::{lower, quote};
use docket_base::url::Url;
use docket_base::{clean, command_token, files, forget_typed, http, line, no_token, refuse, static_token, Account, Can, Code, Ctx, Error, Report, Result, Secret, Time, TokenSource};
use docket_core::{Client, Config, Rules};
use std::collections::BTreeMap;
use std::fs::{File, OpenOptions};
use std::io::{BufRead, BufReader, Write};
use std::os::fd::AsFd;
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::mpsc::channel;
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// The commands for profiles and for a host program.
pub fn commands() -> Vec<Command> {
    let mut login = Command::new(
        "login",
        "[profile]",
        (0, 1),
        "connect to a tracker, and save it under a name; it asks for what the flags do not give. The name of a profile that is there asks only for a new token",
        |w| show!(login(w)?),
    )
    .example("home --tracker vikunja --address https://tasks.example.com\nwork --tracker jira --address https://example.atlassian.net --account you@example.com")
    .flag("tracker", Kind::Text, format!("one of: {}", trackers::names()))
    .flag("address", Kind::Text, "address of the tracker")
    .flag("account", Kind::Text, "account of the token, for a tracker that needs it")
    .flag("token-command", Kind::Text, "command that prints the token; docket then stores the command and no token")
    .flag("with-token", Kind::Bool, "read the token from the standard input")
    .flag("rules", Kind::Text, "file with the rules of the projects")
    .flag("project", Kind::Many, "key of a project that belongs to this profile; can be repeated; without it every key does")
    .flag("option", Kind::Many, "more settings of the tracker as name=value; can be repeated");
    login.waits = true;
    let mut dialog = Command::new("dialog", "<dialog>", (1, 1), "run a dialog for a program that asks the person in its own window; it talks with JSON lines", serve)
        .example("login\nlogin --resume k3f9")
        .flag("resume", Kind::Text, "go on with the unfinished dialog with this id");
    dialog.waits = true;
    vec![
        login,
        Command::new("status", "", (0, 0), "list the profiles, whether the token of each works, and which one is in use in this folder", |w| show!(Status::read(w)?)),
        Command::new("switch", "<profile>", (1, 1), "choose the default profile", switch).example("home"),
        Command::new("logout", "<profile>", (1, 1), "forget a profile and its token; the token itself stays valid in the tracker", logout).example("home"),
        Command::new("describe", "", (0, 0), "print what this program is and which profiles it has, for a program that shows it to a person", |w| show!(describe(w)?))
            .example("--json\n--json --check")
            .flag("check", Kind::Bool, "ask the services first if the profiles work")
            .flag("profile", Kind::Text, "with --check: ask only for this profile"),
        dialog,
    ]
}

fn bad_login(cause: impl Into<String>, next: impl Into<String>) -> Error {
    refuse(Code::InvalidInput, "log in", cause, next).into()
}

/// The result of the command login.
struct Login {
    profile: String,
    tracker: String,
    /// Where the token is.
    token: &'static str,
    default: bool,
    report: Report,
}

impl Login {
    fn to_json(&self) -> Value {
        record([
            ("profile", Some((&self.profile).into())),
            ("tracker", Some((&self.tracker).into())),
            ("token", Some(self.token.into())),
            ("default", Some(self.default.into())),
            ("report", Some(self.report.to_json())),
        ])
    }

    /// The result for a person. The whole report is the one of the command check.
    fn text(&self) -> String {
        let r = &self.report;
        let mut out = format!("Logged in to {} as {}.\n", r.account.site, r.account.name);
        let (lacks, missing): (Vec<_>, Vec<_>) = r.abilities.iter().filter(|a| a.can == Can::No).partition(|a| a.missing.is_empty());
        if r.abilities.iter().any(|a| a.can == Can::Partly) {
            out += "You can read. You can write in projects where your account may write.\n";
        } else if missing.is_empty() {
            out += "You can read and write.\n";
        }
        if !missing.is_empty() {
            out += &format!("This token cannot: {}.\n", missing.iter().map(|a| a.name.as_str()).collect::<Vec<_>>().join(", "));
        }
        if !lacks.is_empty() {
            out += &format!("Not possible: {}.\n", lacks.iter().map(|a| a.note.trim_matches(['(', ')'])).collect::<Vec<_>>().join("; "));
        }
        out += &format!("Saved as the profile {}. The token is in {}.", self.profile, self.token);
        out += &if self.default { " It is the default profile.".into() } else { format!(" To make it the default one: docket switch {}", self.profile) };
        clean(&out) + &format!("\nDetails: docket check --profile {}\n", self.profile)
    }
}

/// The profiles with the answers of their trackers.
struct Status {
    profiles: Vec<Line>,
    /// Says why no profile is in use here.
    note: String,
}

struct Line {
    name: String,
    profile: Profile,
    /// The person, or what does not work.
    result: std::result::Result<String, (Option<Code>, String)>,
    default: bool,
    /// Says why a command without a key uses it in this folder, or is empty.
    here: String,
}

impl Status {
    fn read(w: &Work) -> Result<Status> {
        let b = w.read_book()?;
        let (mut here, mut note) = (None, String::new());
        match w.choose("", &Target::default()) {
            Ok(x) => here = Some(x),
            Err(Error::Refusal(r)) => note = format!("no profile is in use here: {}", r.cause),
            Err(e) => return Err(e),
        }
        let all = w.all_profiles(&b);
        let mut results = check(w, &all);
        let line = |(name, profile): (String, Profile)| {
            let result = match results.remove(&name) {
                Some(Ok(me)) => Ok(format!("{} ({})", me.name, me.id)),
                Some(Err(e)) => Err((e.code(), line(e.cause()))),
                None => Err((None, String::new())),
            };
            let here = here.as_ref().filter(|x| x.name == name).map(|x| x.why.clone()).unwrap_or_default();
            Line { default: name == b.default, name, profile, result, here }
        };
        Ok(Status { profiles: all.into_iter().map(line).collect(), note })
    }

    fn to_json(&self) -> Value {
        let line = |x: &Line| {
            let (account, problem, code) = match &x.result {
                Ok(me) => (me, "", ""),
                Err((code, problem)) => (&x.profile.account, problem.as_str(), code.map_or("", Code::name)),
            };
            record([
                ("name", Some((&x.name).into())),
                ("tracker", Some((&x.profile.tracker).into())),
                ("address", Some((&x.profile.address).into())),
                ("account", some(account)),
                ("works", Some(x.result.is_ok().into())),
                ("problem", some(problem)),
                ("code", some(code)),
                ("default", some_true(x.default)),
                ("here", some(&x.here)),
            ])
        };
        record([("profiles", Some(self.profiles.iter().map(line).collect())), ("note", some(&self.note))])
    }

    fn text(&self) -> String {
        let mut out = String::new();
        for x in &self.profiles {
            let mark = if x.here.is_empty() { " " } else { "*" };
            out += &format!("{mark} {}: {} at {}\n", x.name, x.profile.tracker, x.profile.address);
            out += &match &x.result {
                Ok(me) => format!("    the token works: {me}\n"),
                Err((code, problem)) => format!("    does not work: {}: {problem}\n", code.map_or("", Code::name)),
            };
            if !x.here.is_empty() {
                out += &format!("    in use here, because of {}\n", x.here);
            }
        }
        if self.profiles.is_empty() {
            out += "no profiles; make one with: docket login\n";
        } else if !self.note.is_empty() {
            out += &format!("{}\n", self.note);
        }
        clean(&out)
    }
}

/// The result of switch and logout.
fn done(profile: &str, message: String) -> Output {
    Output::Shown { text: format!("{message}\n"), json: record([("profile", Some(profile.into())), ("message", Some(message.into()))]) }
}

/// The book, when it has a profile with this name.
fn saved(w: &Work, tried: &str, name: &str) -> Result<Book> {
    let b = w.read_book()?;
    if !b.profiles.contains_key(name) {
        let next = if b.profiles.is_empty() { "there are none; make one with: docket login".into() } else { format!("use one of: {}", b.names()) };
        return Err(refuse(Code::InvalidInput, tried, format!("there is no saved profile {name}"), next).into());
    }
    Ok(b)
}

fn switch(w: &mut Work) -> Result<Output> {
    let name = &w.c.args[0];
    let mut b = saved(w, "choose the default profile", name)?;
    b.default = name.clone();
    w.write_book(&b)?;
    let more = if w.variables().is_some() { "; DOCKET_SITE is set, and it wins until you unset it" } else { "" };
    Ok(done(name, format!("{name} is the default profile{more}")))
}

fn logout(w: &mut Work) -> Result<Output> {
    let name = &w.c.args[0];
    let mut b = saved(w, "forget the profile", name)?;
    if b.profiles.remove(name).is_some_and(|p| p.token_command.is_empty()) {
        w.app.keychain.remove(name)?;
    }
    if b.default == *name {
        b.default.clear();
    }
    remember(w, [(name.clone(), None)]);
    w.write_book(&b)?;
    Ok(done(name, format!("the profile {name} is forgotten; its token still works, so delete it in the tracker if you do not need it")))
}

/// Asks in the terminal and shows nothing of the answer.
pub fn read_secret(ctx: &Ctx, prompt: &str) -> Result<Option<String>> {
    let Ok(tty) = OpenOptions::new().read(true).write(true).open("/dev/tty") else { return Ok(None) };
    secret_on(ctx, prompt, &tty)
}

fn secret_on(ctx: &Ctx, prompt: &str, mut tty: &File) -> Result<Option<String>> {
    let stty = |args: &[&str]| {
        let done = tty.try_clone().and_then(|tty| std::process::Command::new("stty").args(args).stdin(tty).stdout(Stdio::null()).stderr(Stdio::null()).status());
        done.is_ok_and(|s| s.success())
    };
    // The canonical mode of a terminal cuts a line after about 1000 characters, and a token can be longer.
    if !stty(&["-echo", "-icanon", "min", "1"]) {
        return Ok(None);
    }
    forget_typed(tty);
    let _ = tty.write_all(prompt.as_bytes());
    let (send, answer) = channel();
    let from = tty.try_clone();
    std::thread::spawn(move || {
        let mut raw = vec![];
        let read = from.and_then(|from| BufReader::new(from).read_until(b'\n', &mut raw));
        let _ = send.send(read.map(|_| String::from_utf8_lossy(&raw).trim().to_string()));
    });
    let got = ctx.receive(&answer);
    stty(&["echo", "icanon"]);
    let _ = tty.write_all(b"\n");
    match got {
        Ok(Some(Ok(text))) => Ok(Some(text)),
        Ok(Some(Err(e))) => Err(Error::other(files::words(&e))),
        Ok(None) => Err(Error::other("the terminal closed before an answer")),
        Err(end) => Err(Error::other(end.to_string())),
    }
}

/// Writes the questions of a login. An answer that was typed in the terminal before its question is dropped.
struct Questions<'a, T: AsFd> {
    out: Out,
    from: &'a T,
}

impl<T: AsFd> Write for Questions<'_, T> {
    fn write(&mut self, raw: &[u8]) -> std::io::Result<usize> {
        forget_typed(self.from);
        self.out.write(raw)
    }
    fn flush(&mut self) -> std::io::Result<()> {
        self.out.flush()
    }
}

/// One login.
struct NewLogin<'a> {
    w: &'a Work<'a>,
    x: Profile,
    /// The name of the command line, or empty.
    name: String,
    /// They come from the command line. The dialog does not ask for them.
    options: Vec<String>,
    /// A new token for a profile that is there.
    again: bool,
    report: Option<Report>,
    out: Option<Login>,
}

const LOGIN: describe::Dialog = describe::Dialog { id: "login", title: "Add profile", needs_profile: false };
const AGAIN: describe::Dialog = describe::Dialog { id: "login-again", title: "Reconnect", needs_profile: true };

fn checked_name(name: &str) -> Result<()> {
    if free_name(name) {
        return Ok(());
    }
    let next = format!("use small letters, digits, _ and -; the name {ENVIRONMENT} belongs to DOCKET_SITE");
    Err(bad_login(format!("{} cannot be the name of a profile", quote(name)), next))
}

/// The name of the server in an address, without the port.
fn host_of(address: &str) -> String {
    Url::parse(address).map(|u| u.name().to_string()).unwrap_or_default()
}

/// Reads the options, checks the project keys and gives files their full paths, because docket runs in many folders.
fn complete(w: &Work, x: &mut Profile, t: &Tracker, options: &[String]) -> Result<()> {
    let full = |file: &str| w.c.full(file).map(|path| path.display().to_string());
    for o in options {
        let (name, value) = o.split_once('=').unwrap_or((o, ""));
        if !t.options.contains(&name) || value.is_empty() {
            let mut known = t.options.to_vec();
            known.sort_unstable();
            let next = if known.is_empty() { "it has none".into() } else { format!("use one of: {}, each as name=value", known.join(", ")) };
            return Err(bad_login(format!("{} has no option such as {o}", t.title), next));
        }
        x.options.insert(name.into(), if t.files.contains(&name) { full(value)? } else { value.into() });
    }
    if !x.rules.is_empty() {
        x.rules = full(&x.rules)?;
    }
    let info = t.info();
    match x.projects.iter().find(|p| !(info.project.0)(p)) {
        Some(p) => Err(bad_login(format!("{} is not the key of a project in {}", quote(p), t.title), format!("give a key such as {}", info.project.1))),
        None => Ok(()),
    }
}

impl<'a> NewLogin<'a> {
    fn new(w: &'a Work<'a>) -> NewLogin<'a> {
        NewLogin { w, x: Profile::default(), name: String::new(), options: vec![], again: false, report: None, out: None }
    }

    fn again(w: &'a Work<'a>, name: &str) -> Result<NewLogin<'a>> {
        if name == ENVIRONMENT {
            return Err(bad_login(format!("the profile {ENVIRONMENT} comes from the variable DOCKET_SITE"), "change the variables"));
        }
        let mut x = saved(w, "reconnect the profile", name)?.profiles.remove(name).unwrap_or_default();
        x.token_command.clear(); // the new token goes into the keychain
        Ok(NewLogin { x, name: name.into(), again: true, ..NewLogin::new(w) })
    }

    fn tracker(&self) -> Result<&'static Tracker> {
        Chosen::new(&self.name, self.x.clone()).tracker()
    }

    /// The profile with the present answers.
    fn filled(&self, a: &Answers) -> Profile {
        let mut x = self.x.clone();
        if !self.again {
            (x.tracker, x.address, x.account) = (a.get("tracker").into(), a.get("address").into(), a.get("account").into());
        }
        x
    }

    /// Takes the answers into the profile. Each check calls it, because after a pause the checks before it do not run again.
    fn fill(&mut self, a: &Answers) {
        self.x = self.filled(a);
    }

    /// Refuses a name that another login has.
    fn free(&self, b: &Book, name: &str) -> Result<()> {
        match b.profiles.get(name).filter(|old| !old.same_login(&self.x)) {
            Some(old) => {
                let cause = format!("the profile {name} exists, for {} at {}", old.tracker, old.address);
                Err(refuse(Code::Conflict, "log in", cause, format!("use another name, or remove it with: docket logout {name}")).into())
            }
            None => Ok(()),
        }
    }

    fn check_address(&mut self, ctx: &Ctx, a: &mut Answers) -> std::result::Result<(), Fault> {
        let short = a.get("address").trim_end_matches('/').to_string();
        a.set("address", &short);
        self.fill(a);
        let t = self.tracker()?;
        complete(self.w, &mut self.x, t, &self.options)?;
        let nobody = Settings { address: self.x.address.clone(), account: "nobody".into(), token: Some(no_token()), ..Settings::default() };
        (t.open)(nobody).map_err(|e| Fault::at("address", e))?;
        if !self.name.is_empty() {
            self.free(&self.w.read_book()?, &self.name)?;
        }
        self.reach(ctx).map_err(|e| Fault::at("address", e))
    }

    /// Asks the server for its first page without a token, so that a wrong address is found before the token goes there.
    fn reach(&self, ctx: &Ctx) -> Result<()> {
        let address = self.x.address.clone();
        let host = host_of(&address);
        // Every answer is a good one here, so the trace gives no advice about another try.
        let calls = self.w.calls();
        let trace: http::Tracer = Arc::new(move |t: &http::Trace| calls(&t.without_advice()));
        let client = http::Client::new(http::Config { address, trace: Some(trace), ..http::Config::default() })?;
        let first = http::Request { tried: "read the address".into(), method: "GET", path: "/".into(), ..http::Request::default() };
        match client.call(&ctx.with_timeout(Duration::from_secs(20)), &first) {
            Ok(r) if r.status == 404 && host.ends_with(".atlassian.net") => Err(refuse(Code::NotFound, "read the address", "there is no Jira site at this address", "correct the address").into()),
            Err(e) if e.code() == Some(Code::Network) => Err(refuse(Code::Network, "read the address", format!("there is no answer from {host}"), "check the address and the network").into()),
            // Another refusal, such as for a page on another server, is an answer too.
            _ => Ok(()),
        }
    }

    /// The address that gets the token. The service of the tracker tells it, because it is the one that sends the token.
    fn endpoint(&self, x: &Profile) -> String {
        let Some(t) = trackers::named(&x.tracker) else { return String::new() }; // the dialog counts its steps before there is an answer
        let nobody = Settings { address: x.address.clone(), account: "nobody".into(), token: Some(no_token()), options: x.options.clone(), ..Settings::default() };
        // With an error no token goes anywhere: the check of this step opens the same service and stops there.
        (t.open)(nobody).map(|o| o.service.endpoint()).unwrap_or_default()
    }

    /// Reads the account and the rights with a token. Nothing is saved before that.
    fn read_report(&self, ctx: &Ctx, token: TokenSource) -> Result<Report> {
        let x = &self.x;
        let s = Settings { address: x.address.clone(), account: x.account.clone(), token: Some(token), options: x.options.clone(), read_only: true, trace: Some(self.w.calls()) };
        let service = (self.tracker()?.open)(s)?.service;
        let rules = x.load_rules()?.map(|r| Arc::new(r) as Arc<dyn Rules>);
        Client::new(service, Config { rules, ..Config::default() })?.check(ctx, "")
    }

    fn check_token(&mut self, ctx: &Ctx, a: &Answers) -> std::result::Result<(), Fault> {
        self.fill(a);
        let own = !self.x.token_command.is_empty();
        let source = if own { command_token("sh", &["-c", &self.x.token_command]) } else { static_token(a.secret("token").reveal()) };
        self.report = Some(self.read_report(ctx, source).map_err(|e| {
            let about_token = matches!(e.code(), Some(Code::TokenMissing | Code::TokenRejected | Code::TokenExpired | Code::InvalidInput));
            Fault::at(if about_token && !own { "token" } else { "" }, e)
        })?);
        Ok(())
    }

    fn check_name(&mut self, a: &Answers) -> Result<()> {
        self.fill(a);
        checked_name(a.get("name"))?;
        self.free(&self.w.read_book()?, a.get("name"))
    }

    /// A name for the profile. The same login keeps the name that it has.
    fn proposed(&self, a: &Answers) -> String {
        let Ok(b) = self.w.read_book() else { return String::new() };
        let x = self.filled(a);
        if let Some((name, _)) = b.profiles.iter().find(|(_, p)| p.same_login(&x)) {
            return name.clone();
        }
        let host = lower(&host_of(&x.address));
        let is_number = host.parse::<std::net::IpAddr>().is_ok();
        let of_host = host.split_once('.').map(|(first, _)| first.to_string()).filter(|n| !is_number && n != "www" && free_name(n));
        let numbered = (2..).map(|n| format!("{}-{n}", x.tracker));
        of_host.into_iter().chain([x.tracker.clone()]).chain(numbered).find(|n| !b.profiles.contains_key(n)).unwrap_or_default()
    }
}

impl Dialog for NewLogin<'_> {
    fn steps(&self) -> Vec<Step> {
        let step = |id, working| Step { id, working };
        let token = step("token", "Checking the token");
        if self.again {
            return vec![token];
        }
        vec![step("tracker", ""), step("address", "Checking the address"), token, step("name", "")]
    }

    fn title(&self, a: &Answers) -> String {
        match trackers::named(a.get("tracker")) {
            _ if self.again => format!("Reconnect {}", self.name),
            Some(t) => format!("Connect {}", t.title),
            None => "Connect a tracker".into(),
        }
    }

    fn about(&self, a: &Answers) -> String {
        let host = Url::parse(a.get("address")).map(|u| u.host).unwrap_or_default(); // with the port
        match trackers::named(a.get("tracker")) {
            _ if self.again => format!("{}, {}", self.name, self.x.address),
            Some(t) if host.is_empty() => t.title.into(),
            Some(t) => format!("{}, {host}", t.title),
            None => "New profile".into(),
        }
    }

    fn questions(&self, step: &str, a: &Answers) -> Vec<Question> {
        use dialog::Kind;
        let x = self.filled(a);
        let t = trackers::named(&x.tracker);
        let (address, account, token, token_url) = t.map_or(("", "", "", ""), |t| (t.address, t.account, t.token, t.token_url));
        match step {
            "tracker" => {
                let options = TRACKERS.iter().map(|t| (t.name.to_string(), t.title.to_string())).collect();
                vec![Question { options, required: true, ..Question::new("tracker", Kind::Choice, "Tracker") }]
            }
            "address" => {
                let mut out = vec![Question { placeholder: address.into(), uri: true, required: true, max: 300, ..Question::new("address", Kind::Text, "Address") }];
                if !account.is_empty() {
                    out.push(Question { description: account.into(), required: true, max: 200, ..Question::new("account", Kind::Text, "Account") });
                }
                out
            }
            "token" if !x.token_command.is_empty() => vec![],
            "token" => {
                let link = (!token_url.is_empty()).then_some(("Create a token", token_url.to_string()));
                vec![Question { description: token.into(), link, to: self.endpoint(&x), required: true, ..Question::new("token", Kind::Secret, "Token") }]
            }
            _ => vec![Question { default: self.proposed(a), max: 31, ..Question::new("name", Kind::Text, "Name of the profile") }],
        }
    }

    fn check(&mut self, ctx: &Ctx, step: &str, a: &mut Answers) -> std::result::Result<(), Fault> {
        match step {
            "address" => self.check_address(ctx, a),
            "token" => self.check_token(ctx, a),
            "name" => self.check_name(a).map_err(|e| Fault::at("name", e)),
            _ => Ok(()),
        }
    }

    fn report(&self, step: &str) -> Option<dialog::Report> {
        let r = self.report.as_ref().filter(|_| step == "name")?;
        let answer = |can| match can {
            Can::Yes => "Yes",
            Can::Partly => "In some projects",
            Can::No => "No",
            Can::Unknown => "Unknown",
        };
        let title = |id: &str| ABILITIES.iter().find(|a| a.id == id).map_or(id.to_string(), |a| a.title.into());
        Some(dialog::Report { account: r.account.name.clone(), can: r.abilities.iter().map(|x| (title(&x.name), answer(x.can).into())).collect() })
    }

    /// Stores the profile and its token. The file is read again, because another login can have ended while the person was thinking.
    fn end(&mut self, ctx: &Ctx, a: &Answers) -> Result<String> {
        let w = self.w;
        let name = if self.again { self.name.clone() } else { a.get("name").to_string() };
        let mut b = w.read_book()?;
        if !self.again {
            self.free(&b, &name)?;
        } else if !b.profiles.contains_key(&name) {
            return Err(refuse(Code::Conflict, "log in", format!("the profile {name} was removed in the meantime"), "make it again with: docket login").into());
        }
        let report = self.report.clone().ok_or_else(|| Error::other("the token was not checked"))?;
        let mut place = "the program that you named";
        if self.x.token_command.is_empty() {
            w.app.keychain.put(ctx, &name, &Secret::new(a.secret("token").reveal().trim()))?;
            place = "the keychain";
        }
        b.profiles.insert(name.clone(), self.x.clone());
        if b.default.is_empty() {
            b.default = name.clone();
        }
        w.write_book(&b)?;
        let now = Checked { state: State::Connected, problem: String::new(), account: report.account.id.clone(), address: self.x.address.clone(), at: Time::now() };
        remember(w, [(name.clone(), Some(now))]);
        self.out = Some(Login { default: b.default == name, profile: name.clone(), tracker: self.x.tracker.clone(), token: place, report });
        Ok(name)
    }
}

/// The dialog in the terminal. The flags answer some questions.
fn login(w: &Work) -> Result<Login> {
    let flag = |name: &str| w.c.flags.get(name).to_string();
    let given = Profile {
        tracker: flag("tracker"),
        address: flag("address").trim_end_matches('/').into(),
        account: flag("account"),
        token_command: flag("token-command"),
        projects: w.c.flags.all("project").to_vec(),
        rules: flag("rules"),
        ..Profile::default()
    };
    let with_token = w.c.flags.on("with-token");
    let name = w.c.args.concat();
    if with_token && !given.token_command.is_empty() {
        return Err(bad_login("both --token-command and --with-token were given", "give one of them"));
    }
    let known = [("tracker", &given.tracker), ("address", &given.address), ("account", &given.account)];
    let mut answers: BTreeMap<String, String> = known.into_iter().filter(|(_, v)| !v.is_empty()).map(|(id, v)| (id.to_string(), v.clone())).collect();
    let options = w.c.flags.all("option").to_vec();
    let mut l = NewLogin { x: given.clone(), name: name.clone(), options: options.clone(), ..NewLogin::new(w) };
    let mut about = "";
    if !name.is_empty() {
        checked_name(&name)?;
        if answers.is_empty() && given.token_command.is_empty() && w.read_book()?.profiles.contains_key(&name) {
            l = NewLogin::again(w, &name)?;
            about = &name;
            if !given.projects.is_empty() {
                l.x.projects = given.projects;
            }
            if !given.rules.is_empty() {
                l.x.rules = given.rules;
            }
            let t = l.tracker()?;
            complete(w, &mut l.x, t, &options)?;
        } else {
            answers.insert("name".into(), name.clone());
        }
    }
    if let Some(t) = trackers::named(&given.tracker).filter(|t| t.account.is_empty() && !given.account.is_empty()) {
        return Err(bad_login(format!("{} takes the account from the token", t.title), "leave --account out"));
    }
    let mut secrets = BTreeMap::new();
    if with_token {
        let raw = w.c.env.input.read_all(64 << 10).map_err(|e| Error::other(files::words(&e)))?;
        secrets.insert("token".to_string(), Secret::new(String::from_utf8_lossy(&raw).trim()));
    }
    let mut out = Questions { out: w.c.env.err.clone(), from: &std::io::stdin() };
    let t = dialog::Terminal { input: &mut *w.c.env.input.take(), out: &mut out, secret: &*w.app.secret, answers, secrets, silent: with_token };
    dialog::ask(&w.c.ctx, &mut l, about, t)?;
    l.out.ok_or_else(|| Error::other("the login has no result"))
}

/// The dialogs for a host program.
fn serve(w: &mut Work) -> Result<Output> {
    let w = &*w;
    let new: dialog::Make = match w.c.args[0].as_str() {
        "login" => Box::new(move |_| Ok(Box::new(NewLogin::new(w)))),
        "login-again" => Box::new(move |name| Ok(Box::new(NewLogin::again(w, name)?))),
        other => return Err(refuse(Code::InvalidInput, "read the command line", format!("there is no dialog {}", quote(other)), format!("use one of: {}, {}", LOGIN.id, AGAIN.id)).into()),
    };
    let d = dialog::Definition { dialog: if w.c.args[0] == LOGIN.id { LOGIN } else { AGAIN }, new };
    let dir = w.state_folder()?.join("dialogs");
    dialog::sweep(&dir, Time::now());
    let resume = w.c.flags.get("resume").to_string();
    let host = dialog::Host { input: w.c.env.input.take(), out: Box::new(w.c.env.out.clone()), dir, resume, idle: None, limit: Some(w.c.timeout), now: None };
    dialog::serve(&w.c.ctx, &d, host)?;
    Ok(Output::Plain(String::new()))
}

/// The last answer of a tracker about a profile. It holds no secret.
struct Checked {
    state: State,
    problem: String,
    account: String,
    /// Says which login was checked, because a name can get another one.
    address: String,
    at: Time,
}

impl Checked {
    fn to_json(&self) -> Value {
        record([
            ("state", Some(self.state.name().into())),
            ("problem", some(&self.problem)),
            ("account", some(&self.account)),
            ("address", Some((&self.address).into())),
            ("at", Some(self.at.exact().into())),
        ])
    }

    fn read(v: &Value) -> Option<Checked> {
        let text = |key: &str| v.get(key).text().to_string();
        Some(Checked { state: State::named(v.get("state").text()), problem: text("problem"), account: text("account"), address: text("address"), at: Time::parse(v.get("at").text())? })
    }
}

fn checks_file(w: &Work) -> Result<PathBuf> {
    Ok(w.state_folder()?.join("checks.json"))
}

fn last_checks(w: &Work) -> BTreeMap<String, Checked> {
    let raw = checks_file(w).ok().and_then(|f| std::fs::read(f).ok()).unwrap_or_default();
    let all = json::parse_bytes(&raw).unwrap_or_default();
    all.members().iter().filter_map(|(name, v)| Some((name.clone(), Checked::read(v)?))).collect()
}

/// Keeps the results for docket describe. None forgets a profile. A failure is no loss: the state is "unknown" then.
fn remember(w: &Work, now: impl IntoIterator<Item = (String, Option<Checked>)>) {
    let mut all = last_checks(w);
    for (name, x) in now {
        match x {
            Some(x) => all.insert(name, x),
            None => all.remove(&name),
        };
    }
    if let Ok(file) = checks_file(w) {
        let v = Value::Object(all.iter().map(|(name, x)| (name.clone(), x.to_json())).collect());
        let _ = files::replace(&file, v.encode().as_bytes());
    }
}

/// Asks the tracker of each profile whose token it has, all at the same time.
fn check(w: &Work, all: &BTreeMap<String, Profile>) -> BTreeMap<String, Result<Account>> {
    let results = Mutex::new(BTreeMap::new());
    std::thread::scope(|scope| {
        for (name, x) in all {
            let results = &results;
            scope.spawn(move || {
                let result = w.open(&Chosen::new(name, x.clone())).and_then(|o| o.service.account(&w.c.ctx));
                lock(results).insert(name.clone(), result);
            });
        }
    });
    let results = results.into_inner().unwrap_or_else(|e| e.into_inner());
    let kept = results.iter().map(|(name, result)| {
        let account = result.as_ref().map(|me| me.id.clone()).unwrap_or_default();
        let problem = result.as_ref().err().map(|e| line(e.cause())).unwrap_or_default();
        (name.clone(), Some(Checked { state: State::of(result), problem, account, address: all[name].address.clone(), at: Time::now() }))
    });
    remember(w, kept);
    results
}

const fn reads(id: &'static str, title: &'static str) -> describe::Ability {
    describe::Ability { id, title, writes: false }
}

const fn writes(id: &'static str, title: &'static str) -> describe::Ability {
    describe::Ability { id, title, writes: true }
}

/// The words for a person.
const ABILITIES: [describe::Ability; 17] = [
    reads("show", "Read issues"),
    reads("search", "Search issues"),
    reads("changelog", "Read the history of an issue"),
    reads("find-person", "Find people"),
    writes("create", "Create issues"),
    writes("comment", "Comment"),
    writes("edit-comment", "Change own comments"),
    writes("set", "Change fields and labels"),
    writes("assign", "Assign issues"),
    writes("move", "Move issues"),
    writes("link", "Link issues"),
    writes("attach", "Attach files"),
    writes("create-project", "Create projects"),
    writes("edit-project", "Change projects"),
    writes("delete-project", "Delete projects"),
    writes("edit-statuses", "Change the statuses of a project"),
    writes("edit-fields", "Change custom fields"),
];

/// It has one colour, the one of the text around it.
const ICON: &str = include_str!("icon.svg");

fn describe(w: &Work) -> Result<describe::Tool> {
    let only = w.c.flags.get("profile");
    let ask = w.c.flags.on("check");
    if !only.is_empty() && !ask {
        return Err(refuse(Code::InvalidInput, "read the command line", "--profile belongs to --check", "add --check").into());
    }
    let b = w.read_book()?;
    let all = w.all_profiles(&b);
    if ask && only.is_empty() {
        check(w, &all);
    } else if ask {
        let Some(x) = all.get(only) else {
            return Err(refuse(Code::InvalidInput, format!("check the profile {only}"), "there is none with this name", format!("use one of: {}", list(&all))).into());
        };
        check(w, &[(only.to_string(), x.clone())].into());
    }
    let standard = if all.contains_key(ENVIRONMENT) { ENVIRONMENT } else { &b.default };
    let last = last_checks(w);
    let profile = |(name, x): (&String, &Profile)| {
        let source = if name == ENVIRONMENT { describe::Source::Environment } else { describe::Source::Saved };
        let mut p = describe::Profile { name: name.clone(), kind: x.tracker.clone(), source, address: x.address.clone(), account: x.account.clone(), default: name == standard, ..Default::default() };
        if let Some(y) = last.get(name).filter(|y| y.address == x.address) {
            (p.state, p.problem, p.checked) = (y.state, y.problem.clone(), Some(y.at));
            if p.account.is_empty() {
                p.account = y.account.clone();
            }
        }
        p
    };
    let out = describe::Tool {
        contract: CONTRACT.into(),
        name: "docket".into(),
        title: "docket".into(),
        version: docket_core::VERSION.into(),
        summary: "Read and change issues in task trackers.".into(),
        icon: Some(describe::Icon::svg(ICON)),
        kinds: TRACKERS.iter().map(|t| describe::Kind { id: t.name.into(), title: t.title.into() }).collect(),
        abilities: ABILITIES.to_vec(),
        dialogs: vec![LOGIN, AGAIN],
        profiles: all.iter().map(profile).collect(),
    };
    out.check()?;
    Ok(out)
}

/// The name that a login proposes for these answers.
#[cfg(test)]
pub fn proposed_name(env: &crate::call::Env, tracker: &str, address: &str, account: &str) -> String {
    let app = crate::work::App { keychain: Arc::new(crate::keychain::System::here()), secret: Arc::new(|_, _| Ok(None)) };
    let c = crate::call::Call { env: env.clone(), ctx: Ctx::background(), args: vec![], flags: Default::default(), timeout: Duration::ZERO, trace: None };
    let mut a = Answers::default();
    for (question, answer) in [("tracker", tracker), ("address", address), ("account", account)] {
        a.set(question, answer);
    }
    NewLogin::new(&Work::new(&app, c)).proposed(&a)
}

#[cfg(test)]
mod tests {
    use super::*;
    use docket_base::dialog::testing::{pty, read_to};

    #[test]
    fn a_token_that_was_typed_before_the_question() {
        let (mut person, tty) = pty();
        let _open = tty.try_clone().unwrap(); // a terminal that no program has open gives nothing more to read
        person.write_all(b"too-early-1234\n").unwrap();
        let got = std::thread::spawn(move || secret_on(&Ctx::background(), "Token: ", &tty));
        read_to(&mut person, "Token: ");
        person.write_all(b"canary-token-0123456789\n").unwrap();
        assert_eq!(got.join().unwrap().unwrap().as_deref(), Some("canary-token-0123456789"));
        assert!(!read_to(&mut person, "\n").contains("canary"), "the terminal shows the token");
    }

    #[test]
    fn an_answer_that_was_typed_before_the_question() {
        let (mut person, tty) = pty();
        person.write_all(b"https://early.example\n").unwrap();
        Questions { out: Out::new(std::io::sink()), from: &tty }.write_all(b"Address: ").unwrap();
        person.write_all(b"https://a.example\n").unwrap();
        let mut line = String::new();
        BufReader::new(&tty).read_line(&mut line).unwrap();
        assert_eq!(line, "https://a.example\n");
    }
}
