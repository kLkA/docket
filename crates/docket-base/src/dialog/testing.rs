//! A host program for a test.

use crate::json::{self, map, Value};
use crate::refusal::Result;
use std::fs::File;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::Shutdown;
use std::os::fd::FromRawFd;
use std::os::unix::net::UnixStream;
use std::ptr::null_mut;
use std::thread::JoinHandle;
use std::time::Duration;

pub struct Host {
    to: UnixStream,
    from: BufReader<UnixStream>,
    program: JoinHandle<Result<()>>,
    /// Everything that the program wrote.
    pub all: String,
}

fn object(pairs: &[(&str, &str)]) -> Value {
    Value::Object(pairs.iter().map(|(k, v)| (k.to_string(), (*v).into())).collect())
}

impl Host {
    /// Runs a program with its input and its output.
    pub fn start(program: impl FnOnce(Box<dyn BufRead + Send>, Box<dyn Write + Send>) -> Result<()> + Send + 'static) -> Host {
        let (host, tool) = UnixStream::pair().unwrap();
        host.set_read_timeout(Some(Duration::from_secs(30))).unwrap();
        let from = BufReader::new(host.try_clone().unwrap());
        let input = Box::new(BufReader::new(tool.try_clone().unwrap()));
        let program = std::thread::spawn(move || program(input, Box::new(tool)));
        Host { to: host, from, program, all: String::new() }
    }

    pub fn raw(&mut self, bytes: &[u8]) {
        self.to.write_all(bytes).unwrap();
    }

    pub fn send(&mut self, v: &Value) {
        self.raw((v.encode() + "\n").as_bytes());
    }

    /// Reads one message.
    pub fn read(&mut self) -> Value {
        let mut line = String::new();
        self.from.read_line(&mut line).expect("the program sent no message");
        self.all += &line;
        json::parse(&line).unwrap()
    }

    /// Reads the next message that does not only say that the program works.
    #[allow(clippy::should_implement_trait)] // it is no iterator, because it waits for the program
    pub fn next(&mut self) -> Value {
        loop {
            let m = self.read();
            if m.get("type").text() != "working" {
                return m;
            }
        }
    }

    /// Starts the dialog. A suggestion is a question, a value and an origin.
    pub fn open(&mut self, profile: &str, suggest: &[(&str, &str, &str)]) -> Value {
        let suggest = suggest.iter().map(|(q, v, o)| (q.to_string(), object(&[("value", v), ("origin", o)]))).collect();
        self.send(&map([("type", "start".into()), ("contract", "1.0".into()), ("profile", profile.into()), ("suggest", Value::Object(suggest))]));
        self.next()
    }

    pub fn send_answer(&mut self, step: &str, values: &[(&str, &str)]) {
        self.send(&map([("type", "answer".into()), ("step", step.into()), ("values", object(values))]));
    }

    pub fn answer(&mut self, step: &str, values: &[(&str, &str)]) -> Value {
        self.send_answer(step, values);
        self.next()
    }

    pub fn secret(&mut self, step: &str, question: &str, value: &str) -> Value {
        self.send(&map([("type", "secret".into()), ("step", step.into()), ("question", question.into()), ("bytes", value.len().into())]));
        self.raw(value.as_bytes());
        self.next()
    }

    /// Sends a message that has only a type, such as `back`.
    pub fn say(&mut self, kind: &str) -> Value {
        self.send(&map([("type", kind.into())]));
        self.next()
    }

    pub fn close(&mut self) {
        self.to.shutdown(Shutdown::Write).unwrap();
    }

    /// Waits for the end of the program.
    pub fn wait(self) -> Result<()> {
        self.program.join().unwrap()
    }
}

/// A terminal for a test: the side of the person, and the side of the program.
pub fn pty() -> (File, File) {
    let (mut person, mut program) = (0, 0);
    // SAFETY: the two numbers live longer than the call, and each new descriptor gets one owner.
    unsafe {
        assert_eq!(libc::openpty(&mut person, &mut program, null_mut(), null_mut(), null_mut()), 0);
        (File::from_raw_fd(person), File::from_raw_fd(program))
    }
}

/// Reads what a terminal shows until a text stands at its end.
pub fn read_to(person: &mut File, end: &str) -> String {
    let mut shown = vec![];
    while !shown.ends_with(end.as_bytes()) {
        let mut one = [0];
        person.read_exact(&mut one).expect("the terminal shows the text");
        shown.push(one[0]);
    }
    String::from_utf8_lossy(&shown).into_owned()
}
