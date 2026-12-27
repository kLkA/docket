//! Asks a person for what docket needs, step by step. One definition serves two runners: [`ask`] asks in the terminal, and [`serve`] talks
//! with a host program over the standard input and output.

mod ask;
mod serve;
#[cfg(any(test, feature = "fake"))]
pub mod testing;
#[cfg(test)]
mod tests;

pub use ask::{ask, Terminal};
pub use serve::{serve, sweep, Host};

use crate::clean::line;
use crate::ctx::{Ctx, End};
use crate::describe;
use crate::json::{map, record, some, some_number, some_true, Value};
use crate::refusal::{refuse, Code, Error, Result};
use crate::secret::Secret;
use crate::text::{duration, quote};
use crate::url::Url;
use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

/// Makes the dialog for a profile. The name is empty when the dialog needs none.
pub type Make<'a> = Box<dyn Fn(&str) -> Result<Box<dyn Dialog + 'a>> + 'a>;

/// A dialog of the program. The description of the program holds its first part.
pub struct Definition<'a> {
    pub dialog: describe::Dialog,
    pub new: Make<'a>,
}

/// One run.
pub trait Dialog: Send {
    fn steps(&self) -> Vec<Step>;
    /// The heading for the present answers, such as "Connect Example".
    fn title(&self, a: &Answers) -> String;
    /// Names a dialog that is not finished, in one short line.
    fn about(&self, a: &Answers) -> String;
    /// The questions of a step, which can depend on earlier answers. Without a question the step is not shown, but it is checked. A question
    /// for a secret stands alone.
    fn questions(&self, step: &str, a: &Answers) -> Vec<Question>;
    /// Looks at the answers of a step. It can change them. A dialog that goes on after a pause does not run the checks of the earlier steps
    /// again, so a step takes what it needs from the answers.
    fn check(&mut self, ctx: &Ctx, step: &str, a: &mut Answers) -> std::result::Result<(), Fault>;
    /// The result of an earlier check, to show beside the questions of a step.
    fn report(&self, _step: &str) -> Option<Report> {
        None
    }
    /// Does what the dialog is for, such as to save a profile, and gives the name of the profile. Nothing may be stored before it.
    fn end(&mut self, ctx: &Ctx, a: &Answers) -> Result<String>;
}

/// A part of a dialog that is answered at once.
#[derive(Clone, Copy, Debug)]
pub struct Step {
    pub id: &'static str,
    /// The person sees it during the check. It is empty when the check is quick.
    pub working: &'static str,
}

/// What a check found out.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Report {
    pub account: String,
    /// Lines such as "Read issues" and "Yes".
    pub can: Vec<(String, String)>,
}

/// The kind of a question.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Choice,
    Text,
    Secret,
}

impl Kind {
    fn name(self) -> &'static str {
        match self {
            Kind::Choice => "choice",
            Kind::Text => "text",
            Kind::Secret => "secret",
        }
    }
}

/// One question.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Question {
    pub id: &'static str,
    pub kind: Kind,
    pub title: &'static str,
    /// One line of help.
    pub description: String,
    /// The page where the person gets the value, with its title. The address must have https.
    pub link: Option<(&'static str, String)>,
    /// The full address that gets a secret, with its scheme and port, as the program will use it. The person reads it before the secret goes
    /// there. Take it from the client that sends the secret and not from the answer, because the two can differ.
    pub to: String,
    /// An example of an answer.
    pub placeholder: String,
    /// It is used when the answer is empty.
    pub default: String,
    /// The answers of a choice with their titles.
    pub options: Vec<(String, String)>,
    /// The answer is an address with http or https.
    pub uri: bool,
    pub required: bool,
    /// The largest number of characters, or zero.
    pub max: usize,
}

/// An error, mostly of one question. The name is empty for an error of the whole step.
#[derive(Clone, Debug, PartialEq)]
pub struct Fault {
    pub question: String,
    pub error: Error,
}

impl Fault {
    pub fn at(question: &str, error: impl Into<Error>) -> Fault {
        Fault { question: question.into(), error: error.into() }
    }
}

impl From<Error> for Fault {
    fn from(error: Error) -> Fault {
        Fault { question: String::new(), error }
    }
}

fn wrong(question: &str, cause: impl Into<String>, next: impl Into<String>) -> Fault {
    Fault::at(question, refuse(Code::InvalidInput, format!("answer the question {question}"), cause, next))
}

/// The answers of one run.
#[derive(Default)]
pub struct Answers {
    /// The profile that the dialog is about, or empty.
    pub profile: String,
    values: BTreeMap<String, String>,
    secrets: BTreeMap<String, Secret>,
    /// Every secret of the run, also a refused one, because an error about it is shown when it is gone from `secrets`.
    used: Vec<Secret>,
}

impl Answers {
    /// An answer that is no secret, or "".
    pub fn get(&self, question: &str) -> &str {
        self.values.get(question).map_or("", |v| v)
    }

    /// Changes an answer, for example to a shorter form.
    pub fn set(&mut self, question: &str, value: &str) {
        self.values.insert(question.into(), value.into());
    }

    /// The answer of a question for a secret. The runners never write it anywhere.
    pub fn secret(&self, question: &str) -> Secret {
        self.secrets.get(question).cloned().unwrap_or_default()
    }

    fn set_secret(&mut self, question: &str, s: Secret) {
        self.used.push(s.clone());
        self.secrets.insert(question.into(), s);
    }

    /// Takes the secrets out of a text.
    fn scrub(&self, text: &str) -> String {
        self.used.iter().fold(text.to_string(), |t, s| s.scrub(&t))
    }

    fn scrubbed(&self, e: Error) -> Error {
        e.map(|r| (r.cause, r.next) = (self.scrub(&r.cause), self.scrub(&r.next)))
    }
}

/// Takes away what a paste brings along: spaces and line ends around it, and the marks of a terminal.
fn tidy(v: &str) -> String {
    v.replace("\x1b[200~", "").replace("\x1b[201~", "").trim().to_string()
}

/// The limit for one check, and for the end.
const CHECK_TIME: Duration = Duration::from_secs(120);

/// The state of a dialog for both runners.
struct Run<'a> {
    d: &'a mut (dyn Dialog + 'a),
    a: Answers,
    steps: Vec<Step>,
    at: usize,
    limit: Duration,
}

impl<'a> Run<'a> {
    fn new(d: &'a mut (dyn Dialog + 'a), profile: &str) -> Run<'a> {
        let steps = d.steps();
        Run { d, a: Answers { profile: profile.into(), ..Answers::default() }, steps, at: 0, limit: CHECK_TIME }
    }

    fn questions(&self, n: usize) -> Vec<Question> {
        self.d.questions(self.steps[n].id, &self.a)
    }

    /// Takes the answers of the present step. It checks what a question says about its answer, because a host may not have done it.
    fn accept(&mut self, qs: &[Question], values: &BTreeMap<String, String>) -> Vec<Fault> {
        let mut out = vec![];
        let mut changed = false;
        for q in qs {
            if q.kind == Kind::Secret {
                out.push(wrong(q.id, "a secret came as a usual answer", "send it as a secret"));
                continue;
            }
            let mut v = tidy(values.get(q.id).map_or("", |v| v));
            if v.is_empty() {
                v = q.default.clone();
            }
            changed |= v != self.a.get(q.id);
            // The answer stays also when it is wrong, so that the person can correct it.
            self.a.set(q.id, &v);
            out.extend(q.check(&v).err());
        }
        for id in values.keys().filter(|id| !qs.iter().any(|q| q.id == **id)) {
            let tried = format!("answer the step {}", self.steps[self.at].id);
            out.push(Fault::at("", refuse(Code::InvalidInput, tried, format!("the step has no question {}", quote(id)), "answer only its questions")));
        }
        if changed {
            self.forget(self.at + 1);
        }
        out
    }

    /// Drops the answers from a step on, because they can depend on an earlier one that is different now.
    fn forget(&mut self, from: usize) {
        let keep: BTreeSet<&str> = (0..from).flat_map(|n| self.questions(n)).map(|q| q.id).collect();
        self.a.values.retain(|id, _| keep.contains(id.as_str()));
        self.a.secrets.retain(|id, _| keep.contains(id.as_str()));
    }

    /// Runs the check of the present step.
    fn check(&mut self, ctx: &Ctx) -> std::result::Result<(), Fault> {
        let (step, d, a) = (self.steps[self.at].id, &mut *self.d, &mut self.a);
        limited(ctx, self.limit, |ctx| d.check(ctx, step, a))
    }

    /// Does what the dialog is for. It is not stopped in the middle, so that nothing is half done.
    fn end(&mut self) -> std::result::Result<String, Fault> {
        limited(&Ctx::background(), self.limit, |ctx| Ok(self.d.end(ctx, &self.a)?))
    }
}

fn limited<T>(ctx: &Ctx, limit: Duration, f: impl FnOnce(&Ctx) -> std::result::Result<T, Fault>) -> std::result::Result<T, Fault> {
    let inner = ctx.with_timeout(limit);
    f(&inner).map_err(|e| {
        if inner.end() == Some(End::TimedOut) && ctx.end().is_none() {
            let cause = format!("there was no result in {}", duration(limit.as_nanos() as i64));
            return Error::from(refuse(Code::Network, "check the answer", cause, "try again later")).into();
        }
        e
    })
}

/// The largest address of [`Question::to`] in characters.
const MAX_TO: usize = 300;

/// Says if an address has http or https and a host.
fn full_address(u: &Url) -> bool {
    matches!(u.scheme.as_str(), "http" | "https") && !u.host.is_empty()
}

impl Question {
    pub fn new(id: &'static str, kind: Kind, title: &'static str) -> Question {
        Question {
            id,
            kind,
            title,
            description: String::new(),
            link: None,
            to: String::new(),
            placeholder: String::new(),
            default: String::new(),
            options: vec![],
            uri: false,
            required: false,
            max: 0,
        }
    }

    /// Says what is wrong with the addresses of a question. A person must be able to trust them, and a host opens the link.
    fn check_addresses(&self) -> Result<()> {
        if let Some((_, url)) = &self.link {
            if line(url) != *url || !Url::parse(url).is_some_and(|u| u.scheme == "https" && full_address(&u)) {
                return Err(Error::other(format!("the link of the question {} is not an address with https", self.id)));
            }
        }
        if self.to.is_empty() {
            return Ok(());
        }
        if self.kind != Kind::Secret {
            return Err(Error::other(format!("the question {} is not for a secret, and it names an address that gets one", self.id)));
        }
        if line(&self.to) != self.to || !Url::parse(&self.to).is_some_and(|u| full_address(&u) && u.user.is_none()) {
            return Err(Error::other(format!("the question {} names something else than an address with http or https that gets the secret", self.id)));
        }
        if self.to.chars().count() > MAX_TO {
            return Err(Error::other(format!("the address that gets the secret of the question {} has more than {MAX_TO} characters", self.id)));
        }
        Ok(())
    }

    fn check(&self, v: &str) -> std::result::Result<(), Fault> {
        if v.is_empty() {
            return if self.required { Err(wrong(self.id, "there was no answer", "answer it")) } else { Ok(()) };
        }
        if v.chars().any(|c| c < ' ' || c == '\x7f') {
            return Err(wrong(self.id, "the answer has a new line or a control character", "write it in one line"));
        }
        if self.max > 0 && v.chars().count() > self.max {
            return Err(wrong(self.id, format!("the answer has more than {} characters", self.max), "write a shorter one"));
        }
        if self.kind == Kind::Choice && !self.options.iter().any(|(value, _)| value == v) {
            return Err(wrong(self.id, format!("{} is not one of the answers", quote(v)), format!("use one of: {}", self.choices())));
        }
        if self.uri && !Url::parse(v).is_some_and(|u| full_address(&u)) {
            return Err(wrong(self.id, "this is not an address", "write it with https:// at the start"));
        }
        Ok(())
    }

    fn choices(&self) -> String {
        self.options.iter().map(|(value, _)| value.as_str()).collect::<Vec<_>>().join(", ")
    }

    /// The question for a host. `value` is what the person has answered before, and `suggested` a value from somebody else with its origin.
    fn to_json(&self, value: &str, suggested: Option<(String, String)>) -> Value {
        let option = |(value, title): &(String, String)| map([("const", value.into()), ("title", title.into())]);
        record([
            ("id", Some(self.id.into())),
            ("kind", Some(self.kind.name().into())),
            ("title", Some(self.title.into())),
            ("description", some(&self.description)),
            ("link", self.link.as_ref().map(|(title, url)| record([("title", Some((*title).into())), ("url", Some(url.into()))]))),
            ("to", some(&self.to)),
            ("placeholder", some(&self.placeholder)),
            ("default", some(&self.default)),
            ("suggested", suggested.map(|(value, origin)| record([("value", Some(value.into())), ("origin", some(&origin))]))),
            ("value", some(value)),
            ("options", (!self.options.is_empty()).then(|| self.options.iter().map(option).collect())),
            ("format", self.uri.then(|| "uri".into())),
            ("required", some_true(self.required)),
            ("max", some_number(self.max as i64)),
        ])
    }
}

impl Report {
    fn to_json(&self) -> Value {
        let can = |(title, answer): &(String, String)| record([("title", Some(title.into())), ("answer", Some(answer.into()))]);
        record([("account", Some((&self.account).into())), ("can", Some(self.can.iter().map(can).collect()))])
    }
}
