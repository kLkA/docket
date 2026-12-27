use super::{tidy, Answers, Dialog, Fault, Kind, Question, Run};
use crate::clean::line;
use crate::ctx::Ctx;
use crate::refusal::{refuse, Code, Error, Result};
use crate::secret::Secret;
use std::collections::{BTreeMap, BTreeSet};
use std::io::{BufRead, Write};

/// How to ask a person in the terminal.
pub struct Terminal<'a> {
    pub input: &'a mut dyn BufRead,
    pub out: &'a mut dyn Write,
    /// Reads a text without showing it. None means that there is no terminal.
    pub secret: &'a dyn Fn(&Ctx, &str) -> Result<Option<String>>,
    /// Answers that are known already, for example from flags. Their questions are not asked, and a wrong one ends the dialog.
    pub answers: BTreeMap<String, String>,
    /// The same for questions for a secret.
    pub secrets: BTreeMap<String, Secret>,
    /// Ask nothing. A question without an answer takes its default or ends the dialog.
    pub silent: bool,
}

/// How often a person can answer a question.
const TRIES: usize = 3;

/// Runs a dialog in the terminal and returns the name of the profile.
pub fn ask(ctx: &Ctx, d: &mut dyn Dialog, profile: &str, mut t: Terminal) -> Result<String> {
    let mut r = Run::new(d, profile);
    while r.at < r.steps.len() {
        t.step(ctx, &mut r)?;
        r.at += 1;
    }
    r.end().map_err(|e| e.error)
}

impl Terminal<'_> {
    fn known(&self, q: &Question) -> bool {
        self.answers.contains_key(q.id) || self.secrets.contains_key(q.id)
    }

    fn step(&mut self, ctx: &Ctx, r: &mut Run) -> Result<()> {
        let qs = r.questions(r.at);
        let usual: Vec<Question> = qs.iter().filter(|q| q.kind != Kind::Secret).cloned().collect();
        // The questions that the person answers now.
        let mut open: BTreeSet<&str> = qs.iter().filter(|q| !self.known(q)).map(|q| q.id).collect();
        let mut values = BTreeMap::new();
        let mut asked = false;
        for n in 1.. {
            for q in &qs {
                let is_open = open.remove(q.id);
                if q.kind == Kind::Secret {
                    if is_open {
                        asked = true;
                        self.ask_secret(ctx, &mut r.a, q)?;
                    } else if let Some(s) = self.secrets.get(q.id) {
                        r.a.set_secret(q.id, s.clone());
                    }
                } else if !is_open {
                    if let Some(v) = self.answers.get(q.id) {
                        values.insert(q.id.to_string(), v.clone());
                    }
                } else if self.silent {
                    if q.required && q.default.is_empty() {
                        return Err(refuse(Code::InvalidInput, format!("answer the question {}", q.id), "there is no answer, and nobody can be asked", format!("give --{}", q.id)).into());
                    }
                } else {
                    asked = true;
                    values.insert(q.id.to_string(), self.ask(q)?);
                }
            }
            let fault = match r.accept(&usual, &values).into_iter().next() {
                Some(e) => e,
                None => match r.check(ctx) {
                    Ok(()) => return Ok(()),
                    Err(e) => e,
                },
            };
            let again = self.again(&qs, &fault);
            if !asked || n == TRIES || again.is_empty() {
                return Err(r.a.scrubbed(fault.error));
            }
            self.write(&format!("{}. Try again.\n", line(&r.a.scrub(fault.error.cause()))))?;
            open.extend(again);
        }
        Ok(())
    }

    /// Names the questions that a new answer can help with. An answer that the caller gave is not asked for.
    fn again<'q>(&self, qs: &'q [Question], fault: &Fault) -> Vec<&'q str> {
        use Code::*;
        if !matches!(fault.error.code(), Some(InvalidInput | TokenMissing | TokenRejected | TokenExpired | NotFound | Conflict)) {
            return vec![];
        }
        let about = |q: &Question| fault.question.is_empty() || fault.question == q.id;
        let asked = |q: &&Question| !self.silent && !self.known(q);
        qs.iter().filter(|q| about(q)).filter(asked).map(|q| q.id).collect()
    }

    fn write(&mut self, text: &str) -> Result<()> {
        self.out.write_all(text.as_bytes()).and_then(|()| self.out.flush()).map_err(|e| Error::other(crate::files::words(&e)))
    }

    fn ask(&mut self, q: &Question) -> Result<String> {
        let enter = if q.default.is_empty() { String::new() } else { format!("Enter for {}", q.default) };
        self.write(&format!("{}{}: ", q.title, in_brackets(&[&q.choices(), &q.description, &q.placeholder, &enter])))?;
        let mut raw = vec![];
        let read = self.input.read_until(b'\n', &mut raw);
        if read.is_err() || raw.is_empty() {
            self.write("\n")?;
            let tried = format!("answer the question {}", q.id);
            return Err(refuse(Code::InvalidInput, tried, "the input ended before there was an answer", format!("answer it, or give --{}", q.id)).into());
        }
        Ok(String::from_utf8_lossy(&raw).into_owned())
    }

    fn ask_secret(&mut self, ctx: &Ctx, a: &mut Answers, q: &Question) -> Result<()> {
        let missing = refuse(Code::InvalidInput, format!("answer the question {}", q.id), "there is no terminal to ask for a secret", "see the help of the command for another way");
        if self.silent {
            return Err(missing.into());
        }
        q.check_addresses()?;
        let to = if q.to.is_empty() { String::new() } else { format!(" for {}", q.to) };
        let help = in_brackets(&[&q.description, q.link.as_ref().map_or("", |(_, url)| url)]);
        let v = (self.secret)(ctx, &format!("{}{to}{help}: ", q.title))?.ok_or(missing)?;
        a.set_secret(q.id, Secret::new(tidy(&v)));
        Ok(())
    }
}

fn in_brackets(parts: &[&str]) -> String {
    let parts: Vec<&str> = parts.iter().copied().filter(|p| !p.is_empty()).collect();
    if parts.is_empty() {
        String::new()
    } else {
        format!(" ({})", parts.join("; "))
    }
}
