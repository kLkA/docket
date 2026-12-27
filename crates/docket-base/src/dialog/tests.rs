use super::testing::Host as Desk;
use super::*;
use crate::files::tests::folder;
use crate::json::Value;
use crate::text::HOUR;
use crate::time::Time;
use std::io::{BufReader, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

const CANARY: &str = "canary-secret-0123456789";

/// An invented tool. Its login has all kinds of steps.
#[derive(Clone, Default)]
struct Notes {
    saved: Arc<Mutex<Vec<String>>>,
    secret: Arc<Mutex<String>>,
    /// The check of the address waits for its end.
    slow: bool,
    stopped: Arc<AtomicBool>,
    broken: Arc<AtomicBool>,
    /// The address that gets the secret.
    to: String,
    /// The page where the person gets the token, when it is another one.
    page: Option<String>,
}

impl Dialog for Notes {
    fn steps(&self) -> Vec<Step> {
        ["kind", "address", "token", "name"].map(|id| Step { id, working: if id == "address" { "Checking the address" } else { "" } }).to_vec()
    }
    fn title(&self, a: &Answers) -> String {
        format!("Connect {}", a.get("kind"))
    }
    fn about(&self, a: &Answers) -> String {
        a.get("address").into()
    }
    fn questions(&self, step: &str, a: &Answers) -> Vec<Question> {
        match step {
            "kind" => vec![Question { required: true, options: vec![("cloud".into(), "Cloud".into()), ("own".into(), "Own server".into())], ..Question::new("kind", Kind::Choice, "Kind") }],
            "address" => {
                let mut out = vec![Question { uri: true, required: true, max: 40, ..Question::new("address", Kind::Text, "Address") }];
                if a.get("kind") == "own" {
                    out.push(Question { required: true, ..Question::new("account", Kind::Text, "Account") });
                }
                out
            }
            "token" => vec![Question {
                to: self.to.clone(),
                link: Some(("Create one", self.page.clone().unwrap_or_else(|| "https://a.example/tokens".into()))),
                ..Question::new("token", Kind::Secret, "Token")
            }],
            _ => vec![Question { default: a.get("kind").into(), ..Question::new("name", Kind::Text, "Name") }],
        }
    }
    #[allow(clippy::while_immutable_condition)]
    fn check(&mut self, ctx: &Ctx, step: &str, a: &mut Answers) -> std::result::Result<(), Fault> {
        if step == "address" {
            // A slow check ends only with the context.
            while self.slow {
                if let Some(end) = ctx.end() {
                    self.stopped.store(true, Ordering::SeqCst);
                    return Err(Error::other(end.to_string()).into());
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            let short = a.get("address").trim_end_matches('/').to_string();
            a.set("address", &short);
            if short == "https://no.example" {
                return Err(Fault::at("address", refuse(Code::NotFound, "read the address", "there are no notes", "correct it")));
            }
        }
        if step == "token" && a.secret("token").reveal() != CANARY {
            return Err(Fault::at("token", refuse(Code::TokenRejected, "read the account", format!("the server did not take {}", a.secret("token").reveal()), "make another")));
        }
        Ok(())
    }
    fn report(&self, step: &str) -> Option<Report> {
        (step == "name").then(|| Report { account: "ana".into(), can: vec![("Read notes".into(), "Yes".into())] })
    }
    fn end(&mut self, _: &Ctx, a: &Answers) -> Result<String> {
        if self.broken.load(Ordering::SeqCst) {
            return Err(Error::other(format!("the keychain does not work with {}", a.secret("token").reveal())));
        }
        self.saved.lock().unwrap().push(a.get("name").into());
        *self.secret.lock().unwrap() = a.secret("token").reveal().into();
        Ok(a.get("name").into())
    }
}

#[derive(Clone, Default)]
struct Options {
    resume: String,
    idle: Option<Duration>,
    limit: Option<Duration>,
    now: Option<Time>,
}

fn start(n: &Notes, dir: &Path, o: Options) -> Desk {
    let (n, dir) = (n.clone(), dir.to_path_buf());
    Desk::start(move |input, out| {
        let dialog = describe::Dialog { id: "login", title: "Add profile", needs_profile: false };
        let d = Definition { dialog, new: Box::new(move |_| Ok(Box::new(n.clone()))) };
        serve(&Ctx::background(), &d, Host { input, out, dir, resume: o.resume, idle: o.idle, limit: o.limit, now: o.now })
    })
}

fn new(n: &Notes) -> Desk {
    start(n, &folder(), Options::default())
}

fn saved_files(dir: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(dir).into_iter().flatten().map(|f| f.unwrap().path()).collect()
}

/// The first question of a step.
fn q(m: &Value) -> &Value {
    &m.get("questions").list()[0]
}

fn is(m: &Value, key: &str, want: &str) {
    assert_eq!(m.get(key).text(), want, "{m:?}");
}

fn code<'a>(m: &'a Value, question: &str) -> &'a str {
    m.get("errors").get(question).get("code").text()
}

/// Goes to the last step.
fn to_name(h: &mut Desk) -> Value {
    h.open("", &[]);
    h.answer("kind", &[("kind", "cloud")]);
    h.answer("address", &[("address", "https://a.example")]);
    h.secret("token", "token", CANARY)
}

#[test]
fn a_whole_dialog() {
    let (n, dir) = (Notes::default(), folder());
    let mut h = start(&n, &dir, Options::default());
    let m = h.open("", &[("address", "https://a.example", "a file")]);
    is(&m, "step", "kind");
    assert_eq!((m.get("number").int(), m.get("of").int(), m.get("back").bool()), (Some(1), Some(4), Some(false)));
    assert_eq!(q(&m).get("options").list().len(), 2);
    let m = h.answer("kind", &[("kind", "x")]);
    assert_eq!((code(&m, "kind"), q(&m).get("value").text()), ("invalid_input", "x"));
    let m = h.answer("kind", &[("kind", "own")]);
    is(&m, "title", "Connect own");
    assert_eq!((m.get("back").bool(), q(&m).get("suggested").get("origin").text(), q(&m).get("value").text()), (Some(true), "a file", ""));
    // Two errors at once, and the answers stay.
    let m = h.answer("address", &[("address", "no address"), ("account", " ")]);
    assert_eq!((m.get("errors").members().len(), q(&m).get("value").text()), (2, "no address"));
    h.send_answer("address", &[("address", "https://no.example"), ("account", "ana")]);
    is(&h.read(), "text", "Checking the address");
    let m = h.read();
    assert_eq!((code(&m, "address"), m.get("errors").get("address").get("text").text()), ("not_found", "there are no notes"));
    let m = h.answer("address", &[("address", "https://a.example/"), ("account", "ana")]);
    is(&m, "about", "https://a.example");
    is(q(&m).get("link"), "url", "https://a.example/tokens");
    let m = h.say("back");
    assert_eq!((q(&m).get("value").text(), m.get("questions").list()[1].get("value").text()), ("https://a.example", "ana"));
    h.answer("address", &[("address", "https://a.example"), ("account", "ana")]);
    let m = h.secret("token", "token", "wrong-secret-9876");
    is(m.get("errors").get("token"), "text", "the server did not take [secret]");
    let m = h.secret("token", "token", &format!("\x1b[200~{CANARY}\x1b[201~\n"));
    is(m.get("report"), "account", "ana");
    is(q(&m), "default", "own");
    assert!(n.saved.lock().unwrap().is_empty(), "something was stored before the last step");
    let m = h.answer("name", &[]);
    assert_eq!((m.get("type").text(), m.get("result").text(), m.get("profile").text()), ("end", "done", "own"));
    assert!(saved_files(&dir).is_empty() && *n.secret.lock().unwrap() == CANARY);
    assert!(!h.all.contains(CANARY) && !h.all.contains("wrong-secret"), "{}", h.all);
    h.wait().unwrap();
}

#[test]
fn pause_and_resume() {
    for idle in [None, Some(Duration::from_millis(400))] {
        let (n, dir) = (Notes::default(), folder());
        let mut h = start(&n, &dir, Options { idle, ..Options::default() });
        is(&to_name(&mut h), "step", "name");
        if idle.is_none() {
            h.close();
        }
        let end = h.next();
        is(&end, "result", "paused");
        h.wait().unwrap();
        let files = saved_files(&dir);
        let text = std::fs::read_to_string(&files[0]).unwrap();
        assert!(files.len() == 1 && !text.contains(CANARY) && text.contains("https://a.example"), "{text}");
        // The token was not saved, so the dialog goes on there.
        let mut h = start(&n, &dir, Options { resume: end.get("dialog").text().into(), ..Options::default() });
        let m = h.open("", &[]);
        is(&m, "step", "token");
        is(&m, "dialog", end.get("dialog").text());
        is(q(&h.say("back")), "value", "https://a.example");
        is(&h.say("cancel"), "result", "cancelled");
        h.wait().unwrap();
        assert!(saved_files(&dir).is_empty() && n.saved.lock().unwrap().is_empty());
    }
}

#[test]
fn resume_of_nothing() {
    let (n, dir) = (Notes::default(), folder());
    let mut h = start(&n, &dir, Options::default());
    h.open("", &[]);
    h.close();
    let id = h.next().get("dialog").text().to_string();
    let later = Time::now().add(8 * 24 * HOUR);
    for (resume, now) in [("abcd", None), ("../../x", None), (id.as_str(), Some(later))] {
        let mut h = start(&n, &dir, Options { resume: resume.into(), now, ..Options::default() });
        let m = h.open("", &[]);
        is(&m, "result", "failed");
        is(m.get("error"), "code", "not_found");
        assert!(h.wait().is_err());
    }
    sweep(&dir, Time::now());
    assert_eq!(saved_files(&dir).len(), 1);
    sweep(&dir, later);
    assert_eq!(saved_files(&dir).len(), 0);
}

/// A check runs while the host closes, cancels or goes back. The program must not wait for the check.
#[test]
fn the_host_stops_a_check() {
    for (how, key, want) in [("close", "result", "paused"), ("cancel", "result", "cancelled"), ("back", "step", "kind")] {
        let n = Notes { slow: true, ..Notes::default() };
        let mut h = new(&n);
        h.open("", &[]);
        h.answer("kind", &[("kind", "cloud")]);
        h.send_answer("address", &[("address", "https://a.example")]);
        h.read();
        let m = if how == "close" {
            h.close();
            h.next()
        } else {
            h.say(how)
        };
        is(&m, key, want);
        assert!(n.stopped.load(Ordering::SeqCst));
    }
}

#[test]
fn a_check_has_a_limit() {
    let mut h = start(&Notes { slow: true, ..Notes::default() }, &folder(), Options { limit: Some(Duration::from_millis(50)), ..Options::default() });
    h.open("", &[]);
    h.answer("kind", &[("kind", "cloud")]);
    let m = h.answer("address", &[("address", "https://a.example")]);
    is(m.get("errors").get(""), "text", "there was no result in 50ms");
}

#[test]
fn a_host_that_breaks_the_contract() {
    let start = "{\"type\":\"start\",\"contract\":\"1.0\"}\n";
    let secret = |n: i64| format!("{start}{{\"type\":\"secret\",\"step\":\"token\",\"question\":\"token\",\"bytes\":{n}}}\n");
    for input in [
        "{\"type\":\"start\",\"contract\":\"2.0\"}\n".to_string(),
        "{\"type\":\"answer\",\"step\":\"kind\"}\n".into(),
        "{\"type\":\"start\",\"contract\":\"1.0\",\"profile\":\"x\"}\n".into(),
        format!("{start}{CANARY}\n"),
        format!("{start}{start}"),
        format!("{start}{}\n", "x".repeat(70 << 10)),
        secret(65537),
        secret(-1),
    ] {
        let mut h = new(&Notes::default());
        h.raw(input.as_bytes());
        let mut m = h.next();
        if m.get("type").text() == "step" {
            m = h.next();
        }
        is(&m, "result", "failed");
        is(m.get("error"), "code", "invalid_input");
        assert!(!h.all.contains(CANARY));
        assert!(!h.wait().unwrap_err().to_string().contains(CANARY));
    }
    let mut h = new(&Notes::default());
    h.open("", &[("token", CANARY, "")]);
    h.answer("kind", &[("kind", "cloud")]);
    is(&h.answer("address", &[("address", "https://a.example")]), "result", "failed");
    assert!(!h.all.contains(CANARY));
}

#[test]
fn messages_that_change_nothing() {
    let mut h = new(&Notes::default());
    h.open("", &[]);
    h.raw(b"\n{\"type\":\"later\",\"new\":1}\n");
    is(&h.next(), "step", "kind");
    let m = h.secret("kind", "kind", CANARY);
    assert_eq!((m.get("step").text(), code(&m, "")), ("kind", "invalid_input"));
    h.answer("kind", &[("kind", "cloud")]);
    // An answer for the step before.
    let m = h.answer("kind", &[("kind", "own")]);
    assert_eq!((m.get("step").text(), m.get("questions").list().len()), ("address", 1));
    h.answer("address", &[("address", "https://a.example")]);
    let m = h.answer("token", &[("token", "x")]);
    assert_eq!((m.get("step").text(), code(&m, "token")), ("token", "invalid_input"));
}

#[test]
fn the_end_fails() {
    let n = Notes::default();
    n.broken.store(true, Ordering::SeqCst);
    let mut h = new(&n);
    to_name(&mut h);
    let m = h.answer("name", &[]);
    is(&m, "step", "name");
    is(m.get("errors").get(""), "text", "the keychain does not work with [secret]");
    n.broken.store(false, Ordering::SeqCst);
    is(&h.answer("name", &[]), "result", "done");
}

#[test]
fn another_answer_forgets_the_later_ones() {
    let mut h = new(&Notes::default());
    to_name(&mut h);
    for _ in 0..3 {
        h.say("back");
    }
    is(q(&h.answer("kind", &[("kind", "own")])), "value", "");
}

fn terminal(n: &mut Notes, input: &str, tokens: &[&str], known: &[(&str, &str)], secret: &str, silent: bool) -> (Result<String>, String, String) {
    let (mut out, prompts) = (vec![], Mutex::new(String::new()));
    let left = Mutex::new(tokens.iter());
    let ask_secret = |_: &Ctx, prompt: &str| {
        prompts.lock().unwrap().push_str(prompt);
        Ok(left.lock().unwrap().next().map(|t| t.to_string()))
    };
    let t = Terminal {
        input: &mut BufReader::new(input.as_bytes()),
        out: &mut out as &mut dyn Write,
        secret: &ask_secret,
        answers: known.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect(),
        secrets: Some(secret).filter(|s| !s.is_empty()).map(|s| ("token".to_string(), Secret::new(s))).into_iter().collect(),
        silent,
    };
    let name = ask(&Ctx::background(), n, "", t);
    let prompts = prompts.lock().unwrap().clone();
    (name, String::from_utf8(out).unwrap(), prompts)
}

const CLOUD: [(&str, &str); 2] = [("kind", "cloud"), ("address", "https://a.example")];

#[test]
fn the_address_that_gets_the_secret() {
    let mut n = Notes { to: "https://a.example:8443/notes".into(), ..Notes::default() };
    let mut h = new(&n);
    h.open("", &[]);
    h.answer("kind", &[("kind", "cloud")]);
    is(q(&h.answer("address", &[("address", "https://a.example")])), "to", &n.to);
    is(q(&h.secret("token", "token", "wrong-secret-9876")), "to", &n.to);
    let (_, _, prompt) = terminal(&mut n, "", &[], &CLOUD, "", false);
    assert!(prompt.starts_with("Token for https://a.example:8443/notes ("), "{prompt}");
    let long = format!("https://a.example/{}", "x".repeat(300));
    for bad in ["a.example", "ftp://a.example", "https://me:pw@a.example", "https://a.example/\u{202e}", &long] {
        let mut h = new(&Notes { to: bad.into(), ..Notes::default() });
        h.open("", &[]);
        h.answer("kind", &[("kind", "cloud")]);
        is(&h.answer("address", &[("address", "https://a.example")]), "result", "failed");
        assert!(h.wait().is_err());
    }
}

#[test]
fn a_link_that_is_no_page() {
    for bad in ["http://a.example", "javascript:alert(1)", "file:///etc/passwd", "a.example", "https://", "https://a.example/\u{202e}", ""] {
        let n = Notes { page: Some(bad.into()), ..Notes::default() };
        let mut h = new(&n);
        h.open("", &[]);
        h.answer("kind", &[("kind", "cloud")]);
        is(&h.answer("address", &[("address", "https://a.example")]), "result", "failed");
        assert!(h.wait().is_err(), "{bad}");
        assert!(terminal(&mut n.clone(), "", &[CANARY], &CLOUD, "", false).0.is_err(), "{bad}");
    }
}

#[test]
fn ask_in_the_terminal() {
    let mut n = Notes::default();
    let (name, out, _) = terminal(&mut n, "x\nown\nhttps://no.example\nana\nhttps://a.example/\n\n", &["bad", CANARY], &[], "", false);
    assert_eq!((name.unwrap().as_str(), n.secret.lock().unwrap().as_str()), ("own", CANARY));
    assert!(out.matches("Try again.").count() == 3 && out.matches("Account").count() == 1 && !out.contains("bad"), "{out}");
    let (name, out, _) = terminal(&mut n, "\n", &[CANARY], &CLOUD, "", false);
    assert_eq!((name.unwrap().as_str(), out.as_str()), ("cloud", "Name (Enter for cloud): "));
    let (name, out, _) = terminal(&mut n, "", &[], &CLOUD, CANARY, true);
    assert_eq!((name.unwrap().as_str(), out.as_str()), ("cloud", ""));
    let before = n.saved.lock().unwrap().len();
    let no_notes = [("kind", "cloud"), ("address", "https://no.example")];
    type Case<'a> = (&'a str, &'a [&'a str], &'a [(&'a str, &'a str)], bool, Code);
    let cases: [Case; 6] = [
        ("", &[], &[], false, Code::InvalidInput),
        ("x\ny\nz\nown\n", &[], &[], false, Code::InvalidInput),
        ("cloud\nhttps://a.example\n", &[], &[], false, Code::InvalidInput), // no terminal
        ("cloud\nhttps://a.example\n", &["a", "b", "c", CANARY], &[], false, Code::TokenRejected),
        ("", &[CANARY], &no_notes, false, Code::NotFound),
        ("", &[CANARY], &[], true, Code::InvalidInput),
    ];
    for (input, tokens, known, silent, want) in cases {
        let (name, out, _) = terminal(&mut n, input, tokens, known, "", silent);
        assert_eq!(name.unwrap_err().code(), Some(want), "{input:?}: {out}");
    }
    assert_eq!(n.saved.lock().unwrap().len(), before);
}
