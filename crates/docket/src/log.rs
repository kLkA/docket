//! The log is for a person who looks for an error later. It names keys, fields, addresses of calls and causes, and never a token, a header, a
//! value of a field, a text or a query.

use crate::call::{lock, Command, Output};
use crate::commands::show;
use crate::flags::Kind;
use crate::profiles::Chosen;
use crate::work::Work;
use docket_base::json::{self, record, some, some_list, some_number, Value};
use docket_base::text::{lower, or, SECOND};
use docket_base::{clean, files, hash, http, refuse, short, Code, Error, Result, Time};
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const SIZE: u64 = 1 << 20;
const FILES: usize = 5;

/// One line of the log: a command, or one call of it to a tracker.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Entry {
    pub time: Time,
    /// It is the same for a command and its calls.
    pub run: String,
    /// It is begin, call or end.
    pub kind: String,
    pub version: String,
    pub command: String,
    /// The names of the flags that were given, without their values.
    pub flags: Vec<String>,
    /// The key of the issue or the project that the command names.
    pub key: String,
    pub profile: String,
    pub tracker: String,
    /// Says why the command used this profile.
    pub chosen: String,
    /// The length of the query of a search.
    pub query: i64,
    pub method: String,
    pub path: String,
    pub params: Vec<String>,
    pub status: i64,
    pub millis: i64,
    /// The code of a refusal, or "error" for another error. The two values after it come from the tracker.
    pub refusal: String,
    pub http_status: i64,
    pub service_code: String,
    /// The start of the hash.
    pub plan: String,
    /// These say what a plan or a write is about, without the values.
    pub action: String,
    pub written: String,
    pub fields: Vec<String>,
    pub different: Vec<String>,
}

impl Entry {
    pub fn of_call(t: &http::Trace) -> Entry {
        Entry {
            kind: "call".into(),
            method: t.method.clone(),
            path: t.path.clone(),
            params: t.query.clone(),
            status: t.status.into(),
            refusal: t.code.map(|c| c.name().into()).unwrap_or_default(),
            millis: t.millis(),
            ..Entry::default()
        }
    }

    fn to_json(&self) -> Value {
        record([
            ("time", Some(self.time.exact().into())),
            ("run", Some((&self.run).into())),
            ("kind", Some((&self.kind).into())),
            ("version", some(&self.version)),
            ("command", some(&self.command)),
            ("flags", some_list(&self.flags)),
            ("key", some(&self.key)),
            ("profile", some(&self.profile)),
            ("tracker", some(&self.tracker)),
            ("chosen", some(&self.chosen)),
            ("query_length", some_number(self.query)),
            ("method", some(&self.method)),
            ("path", some(&self.path)),
            ("params", some_list(&self.params)),
            ("status", some_number(self.status)),
            ("ms", some_number(self.millis)),
            ("refusal", some(&self.refusal)),
            ("http_status", some_number(self.http_status)),
            ("service_code", some(&self.service_code)),
            ("plan", some(&self.plan)),
            ("action", some(&self.action)),
            ("written", some(&self.written)),
            ("fields", some_list(&self.fields)),
            ("different", some_list(&self.different)),
        ])
    }

    fn parse(line: &str) -> Option<Entry> {
        let v = json::parse(line).ok()?;
        let text = |key: &str| v.read_str(key).ok();
        let texts = |key: &str| v.read_strings(key).ok();
        let int = |key: &str| v.read_int(key).ok();
        Some(Entry {
            time: Time::parse(&text("time")?)?,
            run: text("run")?,
            kind: text("kind")?,
            version: text("version")?,
            command: text("command")?,
            flags: texts("flags")?,
            key: text("key")?,
            profile: text("profile")?,
            tracker: text("tracker")?,
            chosen: text("chosen")?,
            query: int("query_length")?,
            method: text("method")?,
            path: text("path")?,
            params: texts("params")?,
            status: int("status")?,
            millis: int("ms")?,
            refusal: text("refusal")?,
            http_status: int("http_status")?,
            service_code: text("service_code")?,
            plan: text("plan")?,
            action: text("action")?,
            written: text("written")?,
            fields: texts("fields")?,
            different: texts("different")?,
        })
    }
}

/// Writes the entries of one command. When it cannot write it does nothing, because a log must not stop a command.
pub struct Journal {
    file: PathBuf,
    start: Time,
    base: Mutex<Entry>,
}

fn file_in(folder: &Path) -> PathBuf {
    folder.join("log/docket.log")
}

/// The present log for 0, the one before it for 1, and so on.
fn older(file: &Path, n: usize) -> PathBuf {
    if n == 0 {
        file.into()
    } else {
        PathBuf::from(format!("{}.{n}", file.display()))
    }
}

impl Journal {
    /// Starts the log of a command. A demo has none, because it changes nothing outside this program.
    pub fn begin(w: &Work, cmd: &Command) -> Option<Arc<Journal>> {
        if !w.c.demo().is_empty() {
            return None;
        }
        let flags = w.c.flags.given.iter().map(|f| f.to_string()).collect();
        let base = Entry { run: lower(&hash::random_text()[..10]), command: cmd.name.into(), flags, ..Entry::default() };
        Some(Arc::new(Journal { file: file_in(&w.state_folder().ok()?), start: Time::now(), base: Mutex::new(base) }))
    }

    pub fn add(&self, mut e: Entry) {
        let base = lock(&self.base);
        (e.time, e.run) = (Time::now(), base.run.clone());
        if self.file.parent().is_none_or(|folder| files::make_folder(folder).is_err()) {
            return;
        }
        rotate(&self.file);
        if let Ok(mut f) = OpenOptions::new().append(true).create(true).mode(0o600).open(&self.file) {
            let _ = f.write_all((e.to_json().encode() + "\n").as_bytes()); // one write, so the lines of two programs do not mix
        }
    }
}

/// Renames a full file. Two programs can come here at the same time, so the one with the lock looks at the size again.
fn rotate(file: &Path) {
    let full = || fs::metadata(file).is_ok_and(|m| m.len() >= SIZE);
    if !full() {
        return;
    }
    let lock = PathBuf::from(format!("{}.lock", file.display()));
    let age = fs::metadata(&lock).and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok());
    if age.is_some_and(|a| a > Duration::from_secs(60)) {
        let _ = fs::remove_file(&lock); // a program ended in the middle
    }
    if files::create_new(&lock).is_err() {
        return;
    }
    if full() {
        for n in (1..FILES).rev() {
            let _ = fs::rename(older(file, n - 1), older(file, n));
        }
    }
    let _ = fs::remove_file(&lock);
}

impl Work<'_> {
    /// Writes the start of the command as soon as the profile is known. So a command that dies has a line too.
    pub fn chose(&self, x: &Chosen) {
        let Some(j) = &self.journal else { return };
        let mut e = {
            let mut base = lock(&j.base);
            (base.profile, base.tracker, base.chosen, base.key) = (x.name.clone(), x.profile.tracker.clone(), x.why.clone(), self.target.key.clone());
            base.clone()
        };
        (e.kind, e.version) = ("begin".into(), docket_core::VERSION.into());
        j.add(e);
    }

    /// Writes the result of the command.
    pub fn end(&self, result: &Result<Output>) {
        let Some(j) = &self.journal else { return };
        let mut e = lock(&j.base).clone();
        (e.kind, e.version, e.plan, e.query) = ("end".into(), docket_core::VERSION.into(), short(&self.hash).into(), self.query as i64);
        e.millis = Time::now().since(j.start) / (SECOND / 1000);
        match result {
            Ok(Output::Plan(p)) => (e.plan, e.action, e.fields) = (short(&p.hash).into(), p.action.clone(), p.changes.iter().map(|c| c.field.clone()).collect()),
            Ok(Output::Written(w)) => (e.action, e.written, e.different) = (w.action.clone(), w.key.clone(), w.different.iter().map(|d| d.field.clone()).collect()),
            Ok(_) => {}
            Err(Error::Refusal(r)) => (e.refusal, e.http_status, e.service_code) = (r.code.name().into(), r.http_status.into(), r.service_code.clone()),
            Err(Error::Other(_)) => e.refusal = "error".into(),
        }
        j.add(e);
    }
}

pub fn command() -> Command {
    Command::new("log", "", (0, 0), "show the last commands with their calls to a tracker, for a person who looks for an error; it holds no token and no text", |w| {
        let limit = w.c.flags.get("limit").parse::<i64>().unwrap_or(20);
        if limit < 1 {
            return Err(refuse(Code::InvalidInput, "read the log", "the limit is out of range", "use 1 or more").into());
        }
        show!(Log::read(&w.state_folder()?, limit as usize, w.c.flags.on("failed"), &lower(w.c.flags.get("plan")))?)
    })
    .example("--failed\n--plan 4a92b0597e2e --json")
    .flag("limit", Kind::Int, "largest number of commands")
    .default("20")
    .flag("failed", Kind::Bool, "only commands that were refused or did not end")
    .flag("plan", Kind::Text, "only commands for the plan with this hash")
}

/// The last commands.
struct Log {
    file: PathBuf,
    entries: Vec<Entry>,
}

impl Log {
    /// `failed` keeps the commands that were refused or did not end, and `plan` the ones with this hash.
    fn read(folder: &Path, limit: usize, failed: bool, plan: &str) -> Result<Log> {
        let file = file_in(folder);
        let mut all = vec![];
        for n in (0..FILES).rev() {
            let raw = files::read_if_there(older(&file, n))?.unwrap_or_default();
            all.extend(String::from_utf8_lossy(&raw).lines().filter_map(Entry::parse));
            // the end of a full disk can cut a line
        }
        let mut runs: Vec<&str> = vec![];
        let mut seen = BTreeSet::new();
        let mut ended = BTreeMap::new();
        for e in &all {
            if seen.insert(e.run.as_str()) {
                runs.push(&e.run);
            }
            if e.kind == "end" {
                ended.insert(e.run.as_str(), (!e.refusal.is_empty(), e.plan.as_str()));
            }
        }
        let wanted = |run: &&&str| {
            let (bad, of) = ended.get(**run).copied().unwrap_or((true, ""));
            (!failed || bad) && (plan.is_empty() || !of.is_empty() && (plan.starts_with(of) || of.starts_with(plan)))
        };
        let keep: BTreeSet<String> = runs.iter().rev().filter(wanted).take(limit).map(|r| r.to_string()).collect();
        all.retain(|e| keep.contains(&e.run));
        Ok(Log { file, entries: all })
    }

    fn to_json(&self) -> Value {
        record([("file", Some(self.file.display().to_string().into())), ("entries", Some(self.entries.iter().map(Entry::to_json).collect()))])
    }

    /// A line for each command, and its calls under it.
    fn text(&self) -> String {
        let mut calls: BTreeMap<&str, Vec<&Entry>> = BTreeMap::new();
        for e in self.entries.iter().filter(|e| e.kind == "call") {
            calls.entry(&e.run).or_default().push(e);
        }
        let done: BTreeSet<&str> = self.entries.iter().filter(|e| e.kind == "end").map(|e| e.run.as_str()).collect();
        let mut out = String::new();
        for e in &self.entries {
            if e.kind == "call" || e.kind == "begin" && done.contains(e.run.as_str()) {
                continue;
            }
            out += &format!("{}  {}  {}", e.time.local(), or(&e.profile, "-"), format!("{} {}", e.command, e.key).trim());
            out += &match (e.kind.as_str(), e.refusal.as_str()) {
                ("begin", _) => "  did not end".into(),
                (_, "") => "  ok".into(),
                (_, code) => format!("  refused: {code}"),
            };
            if e.http_status > 0 {
                out += &format!(" (status {})", e.http_status);
            }
            if e.kind == "end" {
                out += &format!("  {} ms", e.millis);
            }
            if !e.plan.is_empty() {
                out += &format!("  plan {}", e.plan);
            }
            out.push('\n');
            if !e.action.is_empty() {
                out += &format!("    {} {} {}\n", e.action, e.written, e.fields.join(", "));
            }
            if !e.different.is_empty() {
                out += &format!("    not as planned: {}\n", e.different.join(", "));
            }
            for x in calls.get(e.run.as_str()).into_iter().flatten() {
                let answer = if x.status == 0 { format!("no answer ({})", x.refusal) } else { x.status.to_string() };
                let mark = if x.params.is_empty() { "" } else { "?" };
                out += &format!("    {} {}{mark}{} {answer}  {} ms\n", x.method, x.path, x.params.join(","), x.millis);
            }
        }
        if self.entries.is_empty() {
            out += "nothing in the log\n";
        }
        clean(&format!("{out}({})\n", self.file.display()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_stays_small() {
        let folder = crate::tests::folder();
        let j = Journal { file: file_in(&folder), start: Time::now(), base: Mutex::default() };
        for _ in 0..7 {
            j.add(Entry { path: "x".repeat(SIZE as usize), ..Entry::default() });
        }
        assert_eq!(fs::read_dir(folder.join("log")).unwrap().count(), FILES);
    }

    #[test]
    fn a_line_comes_back() {
        let e = Entry { time: Time::now(), run: "a".into(), kind: "end".into(), flags: vec!["json".into()], millis: 3, http_status: 404, ..Entry::default() };
        assert_eq!(Entry::parse(&e.to_json().encode()), Some(e));
        assert_eq!(Entry::parse("{\"time\":\"2030-"), None);
    }
}
