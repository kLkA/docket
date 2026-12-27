use crate::clean::line;
use crate::ctx::Ctx;
use crate::plan::Plan;
use crate::program::{self, Failure};
use crate::refusal::{Error, Result};
use std::fs::{File, OpenOptions};
use std::io::{BufRead, BufReader, Read, Write};
use std::os::fd::{AsFd, AsRawFd};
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

/// Drops what a person typed in a terminal and no program has read yet. A program calls it directly before a question, because a text that was
/// typed before the question is no answer to it. For a file or a pipe it does nothing.
pub fn forget_typed(tty: &impl AsFd) {
    // SAFETY: the descriptor belongs to `tty`, which is open during the call.
    unsafe { libc::tcflush(tty.as_fd().as_raw_fd(), libc::TCIFLUSH) };
}

/// The question, with what a person needs again directly before the answer. A long plan pushes its first lines off the screen, so the service, the
/// account and the target stand here too. Of a long value the start and the end stay, because the end of a target names the profile.
fn question(plan: &Plan) -> String {
    let brief = |text: String| {
        let signs: Vec<char> = line(&text).chars().collect();
        match signs.len() {
            0..=150 => signs.iter().collect(),
            n => format!("{}...{}", signs[..100].iter().collect::<String>(), signs[n - 50..].iter().collect::<String>()),
        }
    };
    let service = brief(format!("{}, {}", plan.service, plan.action));
    format!("\n  service: {service}\n  as:      {}\n  target:  {}\nApply this plan? Type yes: ", brief(plan.account.to_string()), brief(plan.target.clone()))
}

/// Shows the plan and asks a person. Only the full word "yes" is a yes, and only when it is typed after the question.
#[derive(Default)]
pub struct ConfirmTerminal {
    /// Gives the terminal in a test. None opens /dev/tty, so text in a pipe cannot answer the question.
    pub open: Option<Box<dyn Fn() -> Option<Terminal> + Send + Sync>>,
}

/// Asks in a terminal. `forget` drops what was typed before the question.
fn ask(ctx: &Ctx, plan: &Plan, (from, mut to): Terminal, forget: impl FnOnce()) -> Result<Answer> {
    let mut show = |text: &str| to.write_all(text.as_bytes()).and_then(|()| to.flush()).map_err(|_| Error::other("the terminal does not show the plan"));
    show(&plan.text())?;
    forget();
    show(&question(plan))?;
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

/// Asks in a real terminal.
fn ask_on(ctx: &Ctx, plan: &Plan, tty: File) -> Result<Answer> {
    let (Ok(from), Ok(to)) = (tty.try_clone(), tty.try_clone()) else { return Err(Error::other("the terminal cannot be used")) };
    ask(ctx, plan, (Box::new(from), Box::new(to)), || forget_typed(&tty))
}

impl Confirmer for ConfirmTerminal {
    fn confirm(&self, ctx: &Ctx, plan: &Plan) -> Result<Answer> {
        let answer = match &self.open {
            Some(open) => open().map(|t| ask(ctx, plan, t, || ())),
            None => OpenOptions::new().read(true).write(true).open("/dev/tty").ok().map(|tty| ask_on(ctx, plan, tty)),
        };
        answer.unwrap_or_else(|| Err(Error::other("there is no terminal to ask in; a person must apply the plan in a terminal, or sign an approval")))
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
    use crate::dialog::testing::{pty, read_to};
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

    /// What a person sees who confirms this plan.
    fn screen(p: &Plan) -> String {
        let screen = Screen::default();
        let shown = screen.clone();
        let c = ConfirmTerminal { open: Some(Box::new(move || Some((Box::new(&b"no\n"[..]), Box::new(screen.clone()))))) };
        c.confirm(&Ctx::background(), p).unwrap();
        let raw = shown.0.lock().unwrap().clone();
        String::from_utf8(raw).unwrap()
    }

    #[test]
    fn a_long_plan_does_not_hide_who_and_where() {
        let mut p = plan();
        p.service = "wrong\x1b[2Kservice".into();
        p.changes = vec![crate::Change::new("text", "", "harmless\n".repeat(500))];
        let shown = screen(&p);
        let end: Vec<&str> = shown.lines().rev().take(4).collect();
        assert_eq!(end, ["Apply this plan? Type yes: ", "  target:  x", "  as:      Alice (u1) at https://example.com", "  service: wrong\\x1b[2Kservice, set"]);
        assert!(shown.starts_with(&p.text()), "the plan itself changed");
        // A value that is long itself does not push the others away, and its end stays, because the profile stands there.
        p.target = format!("{} (profile work)", "t".repeat(5000));
        assert!(screen(&p).ends_with(&format!("  target:  {}...{} (profile work)\nApply this plan? Type yes: ", "t".repeat(100), "t".repeat(35))));
    }

    #[test]
    fn a_yes_before_the_question_does_not_count() {
        for (typed, yes) in [("no\n", false), ("yes\n", true)] {
            let (mut person, tty) = pty();
            person.write_all(b"yes\nyes\nye").unwrap();
            let answer = std::thread::spawn(move || ask_on(&Ctx::background(), &plan(), tty));
            let shown = read_to(&mut person, "Type yes: ");
            person.write_all(typed.as_bytes()).unwrap();
            assert_eq!(answer.join().unwrap().unwrap().yes, yes, "{typed:?} after {shown}");
        }
    }
}
