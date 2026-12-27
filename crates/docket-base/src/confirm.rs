use crate::ctx::Ctx;
use crate::plan::Plan;
use crate::program::{self, Failure};
use crate::refusal::{Error, Result};
use std::fs::OpenOptions;
use std::io::{BufRead, BufReader, Read, Write};
use std::sync::mpsc::channel;

/// The decision about one plan.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Answer {
    pub yes: bool,
    /// Explains a no.
    pub reason: String,
}

impl Answer {
    pub fn yes() -> Answer {
        Answer { yes: true, reason: String::new() }
    }

    pub fn no(reason: impl Into<String>) -> Answer {
        Answer { yes: false, reason: reason.into() }
    }
}

/// Decides about a plan. An error counts as a no. A program of a person can take this part; see [`ConfirmProgram`].
pub trait Confirmer: Send + Sync {
    fn confirm(&self, ctx: &Ctx, plan: &Plan) -> Result<Answer>;
}

impl<F: Fn(&Ctx, &Plan) -> Result<Answer> + Send + Sync> Confirmer for F {
    fn confirm(&self, ctx: &Ctx, plan: &Plan) -> Result<Answer> {
        self(ctx, plan)
    }
}

/// The two sides of a terminal.
pub type Terminal = (Box<dyn Read + Send>, Box<dyn Write + Send>);

/// Shows the plan and asks a person. Only the full word "yes" is a yes.
#[derive(Default)]
pub struct ConfirmTerminal {
    /// Gives the terminal in a test. None opens /dev/tty, so text in a pipe cannot answer the question.
    pub open: Option<Box<dyn Fn() -> Option<Terminal> + Send + Sync>>,
}

fn terminal() -> Option<Terminal> {
    let tty = OpenOptions::new().read(true).write(true).open("/dev/tty").ok()?;
    Some((Box::new(tty.try_clone().ok()?), Box::new(tty)))
}

impl Confirmer for ConfirmTerminal {
    fn confirm(&self, ctx: &Ctx, plan: &Plan) -> Result<Answer> {
        let Some((from, mut to)) = self.open.as_ref().map_or_else(terminal, |open| open()) else {
            return Err(Error::other("there is no terminal to ask in; a person must apply the plan in a terminal, or sign an approval"));
        };
        write!(to, "{}\nApply this plan? Type yes: ", plan.text()).and_then(|()| to.flush()).map_err(|_| Error::other("the terminal does not show the plan"))?;
        let (send, answer) = channel();
        std::thread::spawn(move || {
            let mut raw = Vec::new();
            let _ = BufReader::new(from).read_until(b'\n', &mut raw);
            let _ = send.send(raw);
        });
        let raw = ctx.receive(&answer).map_err(|e| Error::Other(e.to_string()))?.unwrap_or_default();
        if raw.is_empty() {
            return Err(Error::other("the terminal closed before an answer"));
        }
        Ok(if String::from_utf8_lossy(&raw).trim() == "yes" { Answer::yes() } else { Answer::no("the person did not type yes") })
    }
}

/// Asks an external program. It gets the plan as JSON on standard input. Exit status 0 is a yes, and 1 is a no with the first line of its
/// output as the reason. Everything else is an error, so it is a no too. The JSON also holds the payload, the raw input of the write.
///
/// The end of the context stops the program and the processes that it started. The program has no terminal, so it cannot ask in the one of its
/// caller; [`ConfirmTerminal`] does that.
pub struct ConfirmProgram {
    pub path: String,
    pub args: Vec<String>,
    /// The whole environment of the program.
    pub env: Vec<(String, String)>,
}

impl Confirmer for ConfirmProgram {
    fn confirm(&self, ctx: &Ctx, plan: &Plan) -> Result<Answer> {
        match program::run(ctx, &self.path, &self.args, Some(self.env.clone()), plan.to_json().encode().as_bytes()) {
            Ok(_) => Ok(Answer::yes()),
            Err(Failure::Status(status, out)) if status.code() == Some(1) => Ok(Answer::no(String::from_utf8_lossy(&out).trim().split('\n').next().unwrap_or(""))),
            Err(e) => Err(Error::Other(format!("the confirmation program: {e}"))),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plan::tests::plan;
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    fn sh(script: &str) -> ConfirmProgram {
        ConfirmProgram { path: "/bin/sh".into(), args: vec!["-c".into(), script.into()], env: vec![("PATH".into(), "/usr/bin:/bin".into())] }
    }

    #[test]
    fn a_program_answers() {
        std::env::set_var("DOCKET_TEST_SECRET", "x");
        let (ctx, p) = (Ctx::background(), plan());
        assert_eq!(sh(r#"grep -q '"action":"set"' && test -z "$DOCKET_TEST_SECRET""#).confirm(&ctx, &p).unwrap(), Answer::yes());
        assert_eq!(sh("echo not today; echo x; exit 1").confirm(&ctx, &p).unwrap(), Answer::no("not today"));
        for c in [sh("exit 2"), sh("kill -9 $$"), ConfirmProgram { path: "/no/such/program".into(), args: vec![], env: vec![] }] {
            assert!(c.confirm(&ctx, &p).is_err());
        }
        // The program has no terminal.
        assert_eq!(sh("read x </dev/tty && exit 0; exit 1").confirm(&ctx, &p).unwrap(), Answer::no(""));
    }

    #[test]
    fn a_child_that_stays_does_not_change_the_answer() {
        for (script, want) in [("sleep 8 & exit 0", Answer::yes()), ("echo no time; sleep 8 & exit 1", Answer::no("no time"))] {
            let start = Instant::now();
            assert_eq!(sh(script).confirm(&Ctx::background(), &plan()).unwrap(), want);
            assert!(start.elapsed() < Duration::from_secs(5));
        }
    }

    #[test]
    fn the_end_of_the_time_stops_the_whole_program() {
        let mark = crate::files::tests::folder().join("mark");
        let start = Instant::now();
        let script = format!("(sleep 1; echo x >'{}'; sleep 8) & wait", mark.display());
        assert!(sh(&script).confirm(&Ctx::background().with_timeout(Duration::from_millis(200)), &plan()).is_err());
        assert!(start.elapsed() < Duration::from_millis(900));
        std::thread::sleep(Duration::from_millis(1500));
        assert!(!mark.exists(), "the child of the program still runs");
    }

    #[derive(Clone, Default)]
    struct Screen(Arc<Mutex<Vec<u8>>>);

    impl Write for Screen {
        fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().write(b)
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn a_person_types_yes() {
        for (typed, yes) in [("yes\n", true), (" yes \r\n", true), ("y\n", false), ("\n", false), ("no\n", false), ("yes please\n", false)] {
            let screen = Screen::default();
            let shown = screen.clone();
            let c = ConfirmTerminal { open: Some(Box::new(move || Some((Box::new(typed.as_bytes()), Box::new(screen.clone()))))) };
            assert_eq!(c.confirm(&Ctx::background(), &plan()).unwrap().yes, yes, "{typed:?}");
            assert!(String::from_utf8_lossy(&shown.0.lock().unwrap()).contains(r#""a" -> "b""#));
        }
        for open in [|| None, || Some((Box::new(std::io::empty()) as Box<dyn Read + Send>, Box::new(std::io::sink()) as Box<dyn Write + Send>))] {
            assert!(ConfirmTerminal { open: Some(Box::new(open)) }.confirm(&Ctx::background(), &plan()).is_err());
        }
    }
}
