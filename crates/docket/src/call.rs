//! Turns a command line into a call of a command, and its result into text or JSON with an exit status.

use crate::completion;
use crate::flags::{self, sorted, Flag, Kind, Values};
use crate::help;
use crate::version;
use crate::work::{App, Work};
use docket_base::json::{indent, record, Value};
use docket_base::text::{parse_duration, quote};
use docket_base::{clean, files, http, refuse, Code, Confirmer, Ctx, Error, Plan, PlanOptions, Result};
use docket_core::Written;
use std::io::{self, BufRead, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

/// What a command returns.
pub enum Output {
    /// The help or a script. It is text with `--json` too.
    Plain(String),
    Shown {
        json: Value,
        text: String,
    },
    Plan(Box<Plan>),
    Written(Box<Written>),
}

impl Output {
    fn text(&self) -> String {
        match self {
            Output::Plain(s) | Output::Shown { text: s, .. } => s.clone(),
            Output::Plan(p) => p.text(),
            Output::Written(w) => w.text(),
        }
    }

    fn json(&self) -> Option<Value> {
        match self {
            Output::Plain(_) => None,
            Output::Shown { json, .. } => Some(json.clone()),
            Output::Plan(p) => Some(p.to_json()),
            Output::Written(w) => Some(w.to_json()),
        }
    }
}

/// What a command has around it.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Around {
    /// It is not in the log.
    Nothing,
    Log,
    /// It works with one profile, so it has the flag `--profile`.
    Profile,
}

/// One command. Its name can have two words, such as `plan move`.
pub struct Command {
    pub name: &'static str,
    /// The arguments, such as `<key> <status>`.
    pub args: String,
    pub help: String,
    /// The arguments of an example, and each line is one example. A command that needs no argument is its own example.
    pub example: &'static str,
    /// The smallest and the largest number of arguments.
    pub count: (usize, usize),
    pub flags: Vec<Flag>,
    /// The command waits for a person. Then `--timeout` does not end it, and it is the limit of each check of a dialog instead.
    pub waits: bool,
    pub around: Around,
    pub run: fn(&mut Work) -> Result<Output>,
}

impl Command {
    pub fn new(name: &'static str, args: impl Into<String>, count: (usize, usize), help: impl Into<String>, run: fn(&mut Work) -> Result<Output>) -> Command {
        Command { name, args: args.into(), help: help.into(), example: "", count, flags: vec![], waits: false, around: Around::Nothing, run }
    }

    pub fn example(mut self, text: &'static str) -> Command {
        self.example = text;
        self
    }

    pub fn flag(mut self, name: &'static str, kind: Kind, usage: impl Into<String>) -> Command {
        self.flags.push(Flag::new(name, kind, usage));
        self
    }

    /// Shows a default for the last flag.
    pub fn default(mut self, value: &'static str) -> Command {
        if let Some(f) = self.flags.last_mut() {
            f.default = value;
        }
        self
    }

    /// The flags of the command alone, by name.
    pub fn own_flags(&self) -> Vec<Flag> {
        let mut all = self.flags.clone();
        if self.around == Around::Profile {
            all.push(Flag::new("profile", Kind::Text, "use this profile and not the one of the folder or the default one"));
        }
        sorted(all)
    }
}

/// An output that several threads can use.
#[derive(Clone)]
pub struct Out(Arc<Mutex<Box<dyn Write + Send>>>);

impl Out {
    pub fn new(to: impl Write + Send + 'static) -> Out {
        Out(Arc::new(Mutex::new(Box::new(to))))
    }
}

impl Write for Out {
    fn write(&mut self, raw: &[u8]) -> io::Result<usize> {
        lock(&self.0).write(raw)
    }
    fn write_all(&mut self, raw: &[u8]) -> io::Result<()> {
        lock(&self.0).write_all(raw)
    }
    fn flush(&mut self) -> io::Result<()> {
        lock(&self.0).flush()
    }
}

pub fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// The standard input. A dialog takes it for a thread of its own.
#[derive(Clone)]
pub struct Input(Arc<Mutex<Box<dyn BufRead + Send>>>);

impl Input {
    pub fn new(from: impl BufRead + Send + 'static) -> Input {
        Input(Arc::new(Mutex::new(Box::new(from))))
    }

    pub fn take(&self) -> Box<dyn BufRead + Send> {
        std::mem::replace(&mut *lock(&self.0), Box::new(io::empty()))
    }

    /// Reads up to so many bytes.
    pub fn read_all(&self, limit: u64) -> io::Result<Vec<u8>> {
        let mut raw = vec![];
        self.take().take(limit).read_to_end(&mut raw)?;
        Ok(raw)
    }
}

/// What the program takes from outside.
#[derive(Clone)]
pub struct Env {
    pub input: Input,
    pub out: Out,
    pub err: Out,
    /// A variable that is not set is empty.
    pub var: Arc<dyn Fn(&str) -> String + Send + Sync>,
    /// Replaces the settings file and the question in the terminal, for a test.
    pub confirm: Option<Arc<dyn Confirmer>>,
    /// The folder of settings.json. None is /etc/docket when the file is there, else ~/.config/docket. Only the code of the program can set
    /// it, so that a caller cannot choose who confirms.
    pub settings: Option<PathBuf>,
    pub plans: PlanOptions,
    /// The folder that relative paths start from, and where the search for .docket.yaml begins. None is the one of the process.
    pub here: Option<PathBuf>,
}

impl Env {
    /// The environment of the process.
    pub fn of_process() -> Env {
        Env {
            input: Input::new(io::BufReader::new(io::stdin())),
            out: Out::new(io::stdout()),
            err: Out::new(io::stderr()),
            var: Arc::new(|name| std::env::var_os(name).map(|v| v.to_string_lossy().into_owned()).unwrap_or_default()),
            confirm: None,
            settings: None,
            plans: PlanOptions::default(),
            here: None,
        }
    }
}

/// One run of a command.
pub struct Call {
    pub env: Env,
    pub ctx: Ctx,
    pub args: Vec<String>,
    pub flags: Values,
    /// The limit for the calls to the service.
    pub timeout: Duration,
    /// Prints each request, with `--trace`.
    pub trace: Option<http::Tracer>,
}

impl Call {
    pub fn var(&self, name: &str) -> String {
        (self.env.var)(name)
    }

    /// The full path of a file.
    pub fn full(&self, file: &str) -> Result<PathBuf> {
        match &self.env.here {
            Some(here) => Ok(files::tidy(&here.join(file))),
            None => files::full(Path::new(file)),
        }
    }

    /// The account of the fake service, or "" for the real one.
    pub fn demo(&self) -> &str {
        self.flags.get("demo")
    }

    /// A text of the flag `--name`, or the content of the file of the flag `--name-file`. The file "-" is the standard input.
    pub fn read_text(&self, text: &str, file: &str) -> Result<String> {
        if file.is_empty() {
            return Ok(text.into());
        }
        if !text.is_empty() {
            return Err(refuse(Code::InvalidInput, "read the text", "both a text and a file were given", "give one of them").into());
        }
        let raw = if file == "-" { self.env.input.read_all(u64::MAX).ok() } else { std::fs::read(file).ok() };
        let raw = raw.ok_or_else(|| refuse(Code::InvalidInput, format!("read the text from {file}"), "the file cannot be read", "check the path"))?;
        Ok(String::from_utf8_lossy(&raw).trim_end_matches('\n').to_string())
    }
}

const TIMEOUT: i64 = 120 * docket_base::text::SECOND;

/// The flags of every command.
fn common() -> Vec<Flag> {
    vec![
        Flag::new("demo", Kind::Names(crate::trackers::demos()), "use the built-in fake service"),
        Flag::new("h", Kind::Bool, "print the help"),
        Flag::new("help", Kind::Bool, "print the help"),
        Flag::new("json", Kind::Bool, "print JSON"),
        Flag::new("plan-life", Kind::Time, "how long a new plan works"),
        Flag::new("state-dir", Kind::Text, "folder for the plans"),
        Flag::new("timeout", Kind::Time, "limit for the calls to the service"),
        Flag::new("trace", Kind::Bool, "print each request to the service"),
    ]
}

fn root() -> Vec<Flag> {
    let mut all = common();
    all.push(Flag::new("version", Kind::Bool, "print the version"));
    sorted(all)
}

/// The commands `version` and `completion`, which need no profile, no folder and no keychain.
pub fn own_commands() -> Vec<Command> {
    vec![
        Command::new("version", "", (0, 0), "print the version, the commit and the system", |_| Ok(show_version())),
        Command::new("completion", completion::SHELLS.join(" | "), (1, 1), "print the script that completes commands and flags in a shell; its first lines say how to load it", |w| {
            let list = help::commands().into_iter().map(|c| completion::Command {
                name: c.name.into(),
                flags: sorted(common().into_iter().chain(c.own_flags()).collect()),
                words: if c.name == "completion" { completion::SHELLS.to_vec() } else { vec![] },
                file: c.args.contains("<file>"),
                help: c.help,
            });
            let script = completion::script(&w.c.args[0], "docket", root(), list.collect());
            Ok(Output::Plain(script.map_err(|e| refuse(Code::InvalidInput, "read the command line", e, "see docket completion --help"))?))
        })
        .example("bash"),
    ]
}

fn show_version() -> Output {
    Output::Shown { json: version::THIS.to_json(), text: version::THIS.text() }
}

/// The exit status of a program that the system stops because nobody reads its output.
const NOBODY_READS: i32 = 128 + libc::SIGPIPE;

/// Runs one command and returns the exit status.
pub fn run(app: &App, ctx: &Ctx, args: &[String], mut env: Env) -> i32 {
    let mut values = Values::default();
    let result = start(app, ctx, args, &env, &mut values);
    let as_json = values.on("json");
    let error = match result {
        Ok(output) => {
            let text = output.json().filter(|_| as_json).map_or_else(|| output.text(), |v| pretty(&v));
            match env.out.write_all(text.as_bytes()).and_then(|()| env.out.flush()) {
                Ok(()) => return 0,
                Err(e) if e.kind() == io::ErrorKind::BrokenPipe => return NOBODY_READS,
                Err(e) => Error::other(files::words(&e)),
            }
        }
        Err(e) => e,
    };
    let (text, exit) = match (&error, as_json) {
        (Error::Refusal(r), true) => (pretty(&r.to_json()), r.code.exit()),
        (Error::Refusal(r), false) => (r.text(), r.code.exit()),
        (Error::Other(e), true) => {
            let next = "read the cause; the error is on this computer or in the program, and it is not an answer of the service";
            (pretty(&refuse(Code::Internal, "run docket", e, next).to_json()), 1)
        }
        (Error::Other(e), false) => (format!("docket: {}\n", clean(e)), 1),
    };
    let _ = env.err.write_all(text.as_bytes());
    exit
}

fn pretty(v: &Value) -> String {
    indent(&v.plain()) + "\n"
}

fn start(app: &App, ctx: &Ctx, args: &[String], env: &Env, values: &mut Values) -> Result<Output> {
    // The program or the command whose help explains a wrong command line.
    let mut about = "docket".to_string();
    let usage = |about: &str, cause: String| Error::from(refuse(Code::InvalidInput, "read the command line", cause, format!("see {about} --help")));
    let mut rest = values.first(&root(), args).map_err(|e| usage(&about, e))?;
    if values.on("version") {
        return Ok(show_version());
    }
    let mut wants_help = false;
    if rest.first().is_some_and(|w| w == "help") {
        wants_help = true;
        rest = values.parse(&common(), &rest[1..]).map_err(|e| usage(&about, e))?;
    }
    if rest.is_empty() {
        return Ok(Output::Plain(help::program()));
    }
    let all = help::commands();
    let mut name = rest.remove(0);
    let group = format!("{name} ");
    if !all.iter().any(|c| c.name == name) && all.iter().any(|c| c.name.starts_with(&group)) {
        about = format!("docket {name}");
        rest = values.first(&common(), &rest).map_err(|e| usage(&about, e))?;
        if rest.is_empty() {
            return Ok(Output::Plain(help::group(&name)));
        }
        name = group + &rest.remove(0);
    }
    let Some(cmd) = all.into_iter().find(|c| c.name == name) else {
        return Err(usage(&about, format!("there is no command {}", quote(&name))));
    };
    about = format!("docket {name}");
    let flags: Vec<Flag> = common().into_iter().chain(cmd.own_flags()).collect();
    let args = values.parse(&flags, &rest).map_err(|e| usage(&about, e))?;
    if wants_help || values.on("help") || values.on("h") {
        return Ok(Output::Plain(help::command(&cmd)));
    }
    if args.len() < cmd.count.0 || args.len() > cmd.count.1 {
        return Err(usage(&about, format!("the form of the command is: docket {} {}", cmd.name, cmd.args).trim().into()));
    }
    let time = |name: &str| parse_duration(values.get(name)).unwrap_or(0);
    let mut env = env.clone();
    let mut life = time("plan-life");
    let given = (env.var)("DOCKET_PLAN_LIFE");
    if life == 0 && !given.is_empty() {
        life = parse_duration(&given).ok_or_else(|| usage(&about, "DOCKET_PLAN_LIFE is not a time such as 30m or 8h".into()))?;
    }
    if life != 0 {
        env.plans.life = life;
    }
    let timeout = if values.get("timeout").is_empty() { TIMEOUT } else { time("timeout") };
    let timeout = Duration::from_nanos(timeout.max(0) as u64);
    let ctx = if cmd.waits { ctx.clone() } else { ctx.with_limit(timeout) };
    let trace = values.on("trace").then(|| tracer(env.err.clone(), values.on("json")));
    let call = Call { env, ctx, args, flags: values.clone(), timeout, trace };
    Work::new(app, call).execute(&cmd)
}

/// Prints each request on the error output.
fn tracer(err: Out, as_json: bool) -> http::Tracer {
    Arc::new(move |t| {
        let text = if as_json { record([("trace", Some(t.to_json()))]).encode() } else { format!("trace: {t}") };
        let _ = err.clone().write_all((text + "\n").as_bytes());
    })
}

/// The help of the flags of a command.
pub fn flags_help(cmd: &Command) -> String {
    flags::help(&cmd.own_flags())
}
