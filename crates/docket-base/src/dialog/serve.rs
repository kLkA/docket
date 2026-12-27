use super::{tidy, wrong, Answers, Definition, Dialog, Fault, Kind, Question, Run, CHECK_TIME};
use crate::clean::line;
use crate::ctx::Ctx;
use crate::describe;
use crate::files;
use crate::hash::random_text;
use crate::json::{self, map, record, some, Value};
use crate::refusal::{refuse, Code, Error, Result};
use crate::secret::Secret;
use crate::text::{lower, quote};
use crate::time::Time;
use std::collections::BTreeMap;
use std::io::{BufRead, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::time::Duration;

/// The largest line and the largest secret in bytes.
const MAX_MESSAGE: usize = 64 << 10;
const IDLE: Duration = Duration::from_secs(600);
/// How long the answers of an unfinished dialog are kept, in nanoseconds.
const KEEP: i64 = 7 * 24 * crate::text::HOUR;

/// How to talk with a host program.
pub struct Host {
    pub input: Box<dyn BufRead + Send>,
    pub out: Box<dyn Write>,
    /// The folder for the answers of a dialog that is not finished. They never hold a secret.
    pub dir: PathBuf,
    /// The id of such a dialog, or empty for a new one.
    pub resume: String,
    /// The time without a message after which the dialog pauses. None is ten minutes.
    pub idle: Option<Duration>,
    /// The time for one check. None is two minutes.
    pub limit: Option<Duration>,
    pub now: Option<Time>,
}

/// One line of the host. Unknown fields are ignored, so that a newer host works too.
#[derive(Default)]
struct Message {
    kind: String,
    contract: String,
    profile: String,
    /// Values with their origins.
    suggest: BTreeMap<String, (String, String)>,
    step: String,
    values: BTreeMap<String, String>,
    question: String,
    secret: Vec<u8>,
}

/// Why a dialog stops, or why a step is not left.
enum Stop {
    /// The host closed the input, nobody answered for a long time, or the program is interrupted.
    Pause,
    Cancel,
    Back,
    /// An error that the person sees at the step.
    Seen(Fault),
    Failed(Error),
}

impl From<Error> for Stop {
    fn from(e: Error) -> Stop {
        Stop::Failed(e)
    }
}

type Step<T> = std::result::Result<T, Stop>;

enum Event {
    /// An error ends the input.
    Host(Step<Message>),
    Checked(std::result::Result<(), Fault>),
}

/// The saved answers of a dialog that is not finished.
struct Saved {
    dialog: String,
    profile: String,
    step: String,
    values: BTreeMap<String, String>,
    until: Time,
}

impl Saved {
    fn parse(raw: &[u8]) -> Option<Saved> {
        let v = json::parse_bytes(raw).ok()?;
        v.get("values").is_object().then_some(())?;
        Some(Saved {
            dialog: v.read_str("dialog").ok()?,
            profile: v.read_str("profile").ok()?,
            step: v.read_str("step").ok()?,
            values: v.read_texts("values").ok()?,
            until: Time::parse(v.get("until").text())?,
        })
    }
}

struct Session {
    host: Host,
    dialog: describe::Dialog,
    id: String,
    events: Receiver<Event>,
    tell: Sender<Event>,
    suggest: BTreeMap<String, (String, String)>,
    /// There are saved answers.
    file: bool,
}

/// Runs one dialog with a host. The last message says how it ended. The result is an error only when the dialog failed.
pub fn serve(ctx: &Ctx, d: &Definition, mut host: Host) -> Result<()> {
    let (tell, events) = channel();
    let input = std::mem::replace(&mut host.input, Box::new(std::io::empty()));
    let out = tell.clone();
    std::thread::spawn(move || read(input, &out));
    let mut s = Session { host, dialog: d.dialog, id: lower(&random_text()[..12]), events, tell, suggest: BTreeMap::new(), file: false };
    let (mut dialog, profile, old) = match s.start(ctx, d) {
        Ok(x) => x,
        Err(why) => return s.finish(why, &Answers::default()),
    };
    let mut r = Run::new(&mut *dialog, &profile);
    r.limit = s.host.limit.unwrap_or(CHECK_TIME);
    if let Some(old) = old {
        r.a.values = old.values;
        r.at = r.steps.iter().position(|x| x.id == old.step).unwrap_or(0);
    }
    match s.talk(ctx, &mut r) {
        Ok(profile) => {
            s.remove();
            s.write(&record([("type", Some("end".into())), ("result", Some("done".into())), ("profile", some(&profile))]), &r.a)
        }
        Err(Stop::Pause) => {
            // The file is there before the message, because a host that is gone ends this program at the next write.
            let why = s.save(&r).err().map_or(Stop::Pause, Stop::Failed);
            s.finish(why, &r.a)
        }
        Err(why) => {
            s.remove();
            s.finish(why, &r.a)
        }
    }
}

/// Turns the input into messages. The bytes of a secret follow its line, so only this function knows where the next line starts.
fn read(mut input: Box<dyn BufRead + Send>, to: &Sender<Event>) {
    loop {
        let next = message(&mut input);
        let last = next.is_err();
        if matches!(&next, Ok(None)) {
            continue;
        }
        if to.send(Event::Host(next.map(Option::unwrap_or_default))).is_err() || last {
            return;
        }
    }
}

/// Reads one message. None is an empty line.
fn message(input: &mut dyn BufRead) -> Step<Option<Message>> {
    let bad = |cause: String| Stop::Failed(refuse(Code::InvalidInput, "read a message of the host", cause, "correct the host program").into());
    let mut raw = vec![];
    let read = input.take(MAX_MESSAGE as u64 + 1).read_until(b'\n', &mut raw);
    if raw.len() > MAX_MESSAGE {
        return Err(bad(format!("a line has more than {MAX_MESSAGE} bytes")));
    }
    if read.is_err() || raw.last() != Some(&b'\n') {
        return Err(Stop::Pause);
    }
    if raw.trim_ascii().is_empty() {
        return Ok(None);
    }
    // The line is not in the error, because a wrong host may have put the secret there.
    let (mut m, bytes) = parse(&raw).ok_or_else(|| bad("a line is not a JSON object with the fields of the contract".into()))?;
    if m.kind == "secret" {
        let size = usize::try_from(bytes).ok().filter(|n| *n <= MAX_MESSAGE).ok_or_else(|| bad(format!("a secret has more than {MAX_MESSAGE} bytes")))?;
        m.secret = vec![0; size];
        input.read_exact(&mut m.secret).map_err(|_| Stop::Pause)?;
    }
    Ok(Some(m))
}

fn parse(raw: &[u8]) -> Option<(Message, i64)> {
    let v = json::parse_bytes(raw).ok()?;
    v.object().ok()?;
    let text = |key: &str| v.read_str(key).ok();
    let mut suggest = BTreeMap::new();
    for (question, x) in v.read_object("suggest").ok()?.members() {
        suggest.insert(question.clone(), (x.read_str("value").ok()?, x.read_str("origin").ok()?));
    }
    let m = Message {
        kind: text("type")?,
        contract: text("contract")?,
        profile: text("profile")?,
        suggest,
        step: text("step")?,
        values: v.read_texts("values").ok()?,
        question: text("question")?,
        secret: vec![],
    };
    Some((m, v.read_int("bytes").ok()?))
}

fn saved_form(id: &str) -> bool {
    (4..=40).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
}

type Started<'a> = (Box<dyn Dialog + 'a>, String, Option<Saved>);

impl Session {
    fn next(&self, ctx: &Ctx) -> Step<Message> {
        match ctx.with_timeout(self.host.idle.unwrap_or(IDLE)).receive(&self.events) {
            Ok(Some(Event::Host(m))) => m,
            _ => Err(Stop::Pause),
        }
    }

    fn write(&mut self, v: &Value, a: &Answers) -> Result<()> {
        // The last guard. A short secret could be a part of a usual word.
        let text = a.used.iter().filter(|x| x.reveal().len() >= 8).fold(v.encode(), |t, x| x.scrub(&t)) + "\n";
        self.host.out.write_all(text.as_bytes()).and_then(|()| self.host.out.flush()).map_err(|e| Error::other(files::words(&e)))
    }

    /// Sends the last message.
    fn finish(&mut self, why: Stop, a: &Answers) -> Result<()> {
        let end = |result: &str, dialog: &str, error: Option<Value>| record([("type", Some("end".into())), ("result", Some(result.into())), ("dialog", some(dialog)), ("error", error)]);
        let error = match why {
            Stop::Cancel | Stop::Back => {
                let _ = self.write(&end("cancelled", "", None), a);
                return Ok(());
            }
            Stop::Pause => {
                let _ = self.write(&end("paused", &self.id.clone(), None), a);
                return Ok(());
            }
            Stop::Failed(e) => e,
            Stop::Seen(f) => f.error,
        };
        let _ = self.write(&end("failed", "", Some(fault(&error, a))), a);
        Err(a.scrubbed(error))
    }

    fn refuse(&self, cause: impl Into<String>, next: &str) -> Stop {
        Stop::Failed(refuse(Code::InvalidInput, format!("start the dialog {}", self.dialog.id), cause, next).into())
    }

    /// Reads the first message and makes the dialog.
    fn start<'a>(&mut self, ctx: &Ctx, d: &Definition<'a>) -> Step<Started<'a>> {
        let m = match self.next(ctx) {
            Err(Stop::Pause) if saved_form(&self.host.resume) => {
                self.id = self.host.resume.clone(); // the file stays as it is
                return Err(Stop::Pause);
            }
            // Nothing was asked, so there is nothing to save.
            Err(Stop::Pause) => return Err(Stop::Cancel),
            m => m?,
        };
        if m.kind != "start" {
            return Err(self.refuse("the first message is not start", "correct the host program"));
        }
        if !describe::known(&m.contract) {
            let cause = format!("the host uses the contract {}, and this tool knows {}", quote(&m.contract), describe::CONTRACT);
            return Err(self.refuse(cause, "update the older one of the two programs"));
        }
        let old = if self.host.resume.is_empty() { None } else { Some(self.load()?) };
        let profile = old.as_ref().map_or(m.profile, |o| o.profile.clone());
        if self.dialog.needs_profile && profile.is_empty() {
            return Err(self.refuse("the dialog needs a profile", "name it in the first message"));
        }
        if !self.dialog.needs_profile && !profile.is_empty() {
            return Err(self.refuse("the dialog takes no profile", "leave it out of the first message"));
        }
        self.suggest = m.suggest;
        Ok(((d.new)(&profile)?, profile, old))
    }

    /// Asks until the end, and gives the name of the profile.
    fn talk(&mut self, ctx: &Ctx, r: &mut Run) -> Step<String> {
        let mut faults = vec![];
        self.forward(ctx, r).map_err(|e| match e {
            Stop::Seen(f) => Stop::Failed(f.error),
            Stop::Back => Stop::Cancel,
            e => e,
        })?;
        loop {
            self.show(r, &faults)?;
            faults.clear();
            let m = self.next(ctx)?;
            let qs = r.questions(r.at);
            match m.kind.as_str() {
                "cancel" => return Err(Stop::Cancel),
                "back" => {
                    back(r);
                    continue;
                }
                // An answer that came twice.
                "answer" | "secret" if m.step != r.steps[r.at].id => continue,
                "answer" => faults = r.accept(&qs, &m.values),
                "secret" => faults = take(r, &qs, &m).err().into_iter().collect(),
                "start" => return Err(self.refuse("the message start came a second time", "correct the host program")),
                _ => continue,
            }
            if !faults.is_empty() {
                continue;
            }
            match self.answered(ctx, r) {
                Ok(None) => {}
                Ok(Some(profile)) => return Ok(profile),
                Err(Stop::Back) => back(r),
                Err(Stop::Seen(f)) => {
                    faults = vec![f];
                    drop_secret(r);
                }
                Err(e) => return Err(e),
            }
        }
    }

    /// Checks the present step and goes on to the next one with a question, or to the end.
    fn answered(&mut self, ctx: &Ctx, r: &mut Run) -> Step<Option<String>> {
        self.busy(ctx, r)?;
        let from = r.at;
        r.at += 1;
        let moved = self.forward(ctx, r);
        if moved.is_ok() && r.at < r.steps.len() {
            return Ok(None);
        }
        r.at = from;
        moved?;
        // The end is not stopped by the host: a profile without its secret would be worse than one that nobody waits for.
        r.end().map(Some).map_err(Stop::Seen)
    }

    /// Goes to the next step with a question. The ones without are only checked.
    fn forward(&mut self, ctx: &Ctx, r: &mut Run) -> Step<()> {
        while r.at < r.steps.len() && r.questions(r.at).is_empty() {
            self.busy(ctx, r)?;
            r.at += 1;
        }
        Ok(())
    }

    /// Runs a check and listens to the host at the same time, so that a person can cancel and a host can close.
    fn busy(&mut self, ctx: &Ctx, r: &mut Run) -> Step<()> {
        let text = r.steps[r.at].working;
        if !text.is_empty() {
            self.write(&map([("type", "working".into()), ("text", text.into())]), &r.a).map_err(|_| Stop::Pause)?;
        }
        let inner = ctx.with_cancel();
        std::thread::scope(|scope| {
            let (tell, stop) = (self.tell.clone(), inner.clone());
            scope.spawn(move || {
                let _ = tell.send(Event::Checked(r.check(&stop)));
            });
            let mut why = None;
            while let Ok(event) = self.events.recv() {
                let heard = match event {
                    Event::Checked(result) => {
                        return match why {
                            Some(why) => Err(why),
                            None if ctx.end().is_some() => Err(Stop::Pause),
                            None => result.map_err(Stop::Seen),
                        };
                    }
                    Event::Host(Err(e)) => e,
                    Event::Host(Ok(m)) if m.kind == "cancel" => Stop::Cancel,
                    Event::Host(Ok(m)) if m.kind == "back" => Stop::Back,
                    Event::Host(Ok(_)) => continue,
                };
                why.get_or_insert(heard);
                inner.cancel();
            }
            Err(Stop::Pause)
        })
    }

    /// Sends the present step.
    fn show(&mut self, r: &Run, faults: &[Fault]) -> Step<()> {
        let (mut number, mut of, mut can_go_back) = (0, 0, false);
        for n in 0..r.steps.len() {
            if !r.questions(n).is_empty() {
                of += 1;
                can_go_back |= n < r.at;
                if n == r.at {
                    number = of;
                }
            }
        }
        let step = r.steps[r.at].id;
        let qs = r.questions(r.at);
        if qs.len() > 1 && has_secret(&qs) {
            return Err(Error::other(format!("the step {step} asks for a secret and for something else")).into());
        }
        let mut questions = vec![];
        for q in &qs {
            q.check_addresses()?;
            let suggested = self.suggest.get(q.id);
            if q.kind == Kind::Secret {
                if suggested.is_some() {
                    return Err(self.refuse("the host suggests a secret", "correct the host program"));
                }
                questions.push(q.to_json("", None));
            } else {
                questions.push(q.to_json(r.a.get(q.id), suggested.filter(|(value, _)| !value.is_empty()).map(|(value, origin)| (line(value), line(origin)))));
            }
        }
        let mut errors: BTreeMap<&str, Value> = BTreeMap::new();
        for f in faults {
            errors.entry(&f.question).or_insert_with(|| fault(&f.error, &r.a));
        }
        let errors = (!errors.is_empty()).then(|| Value::Object(errors.into_iter().map(|(k, v)| (k.to_string(), v)).collect()));
        let m = record([
            ("type", Some("step".into())),
            ("dialog", Some((&self.id).into())),
            ("step", Some(step.into())),
            ("number", Some(number.into())),
            ("of", Some(of.into())),
            ("back", Some(can_go_back.into())),
            ("title", some(&line(&r.d.title(&r.a)))),
            ("about", some(&line(&r.d.about(&r.a)))),
            ("questions", Some(Value::Array(questions))),
            ("errors", errors),
            ("report", r.d.report(step).map(|x| x.to_json())),
        ]);
        self.write(&m, &r.a).map_err(|_| Stop::Pause)
    }

    fn path(&self, id: &str) -> PathBuf {
        self.host.dir.join(format!("{id}.json"))
    }

    fn remove(&self) {
        if self.file {
            let _ = std::fs::remove_file(self.path(&self.id));
        }
    }

    fn now(&self) -> Time {
        self.host.now.unwrap_or_else(Time::now)
    }

    fn save(&self, r: &Run) -> Result<()> {
        // A secret is not in the file, so the dialog has to ask for it again.
        let at = (0..r.at).find(|n| has_secret(&r.questions(*n))).unwrap_or(r.at);
        let v = record([
            ("contract", Some(describe::CONTRACT.into())),
            ("dialog", Some(self.dialog.id.into())),
            ("profile", some(&r.a.profile)),
            ("step", Some(r.steps[at].id.into())),
            ("values", Some((&r.a.values).into())),
            ("until", Some(self.now().add(KEEP).exact().into())),
        ]);
        files::replace(&self.path(&self.id), v.encode().as_bytes())
    }

    /// Reads the saved answers.
    fn load(&mut self) -> Result<Saved> {
        let gone = || refuse(Code::NotFound, "go on with a dialog", "there is no unfinished dialog with this id; it is kept for 7 days", "start the dialog again");
        if !saved_form(&self.host.resume) {
            return Err(gone().into());
        }
        let raw = files::read_if_there(self.path(&self.host.resume))?.ok_or_else(gone)?;
        let x = Saved::parse(&raw).filter(|x| x.dialog == self.dialog.id && self.now() <= x.until).ok_or_else(gone)?;
        (self.id, self.file) = (self.host.resume.clone(), true);
        Ok(x)
    }
}

fn has_secret(qs: &[Question]) -> bool {
    qs.iter().any(|q| q.kind == Kind::Secret)
}

fn fault(e: &Error, a: &Answers) -> Value {
    record([("code", Some(e.code().unwrap_or(Code::Internal).name().into())), ("text", Some(line(&a.scrub(e.cause())).into()))])
}

fn back(r: &mut Run) {
    if let Some(n) = (0..r.at).rev().find(|n| !r.questions(*n).is_empty()) {
        r.at = n;
    }
    drop_secret(r);
}

/// Forgets the secret of the present step, because the step asks for it again.
fn drop_secret(r: &mut Run) {
    for q in r.questions(r.at) {
        r.a.secrets.remove(q.id);
    }
}

fn take(r: &mut Run, qs: &[Question], m: &Message) -> std::result::Result<(), Fault> {
    if qs.len() != 1 || qs[0].kind != Kind::Secret || qs[0].id != m.question {
        return Err(Fault::at("", refuse(Code::InvalidInput, format!("answer the step {}", m.step), "a secret came, and the step does not ask for this one", "send a usual answer")));
    }
    let v = tidy(&String::from_utf8_lossy(&m.secret));
    if v.is_empty() {
        return Err(wrong(&m.question, "there was no answer", "answer it"));
    }
    r.a.set_secret(&m.question, Secret::new(v));
    Ok(())
}

/// Removes the saved answers that are too old.
pub fn sweep(dir: &Path, now: Time) {
    for file in std::fs::read_dir(dir).into_iter().flatten().flatten().map(|f| f.path()) {
        let old = || Saved::parse(&std::fs::read(&file).ok()?).filter(|x| now > x.until);
        if file.extension().is_some_and(|e| e == "json") && old().is_some() {
            let _ = std::fs::remove_file(&file);
        }
    }
}
