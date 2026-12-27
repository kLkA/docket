use crate::ctx::{Ctx, End};
use crate::files;
use std::io::{Read, Write};
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::process::{Command, ExitStatus, Stdio};
use std::sync::mpsc::{channel, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Far more than a token or the reason of a no needs.
pub(crate) const MAX_OUTPUT: usize = 64 << 10;

#[derive(Debug)]
pub(crate) enum Failure {
    /// The program ended with another status than 0. The output is the one that it wrote.
    Status(ExitStatus, Vec<u8>),
    TooMuch,
    Ended(End),
    Start(String),
}

impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            Failure::Status(s, _) => match (s.code(), s.signal()) {
                (Some(n), _) => write!(f, "exit status {n}"),
                (_, Some(n)) => write!(f, "it was stopped by the signal {n}"),
                _ => write!(f, "it did not end"),
            },
            Failure::TooMuch => f.write_str("it printed too much"),
            Failure::Ended(e) => e.fmt(f),
            Failure::Start(s) => f.write_str(s),
        }
    }
}

enum Event {
    Exit(std::io::Result<ExitStatus>),
    Closed,
    TooMuch,
}

/// Runs a program and returns its standard output. The end of the context, or too much output, stops the program and the processes that it
/// started. Without `env` the program gets the environment of this process.
pub(crate) fn run(ctx: &Ctx, path: &str, args: &[String], env: Option<Vec<(String, String)>>, input: &[u8]) -> Result<Vec<u8>, Failure> {
    ctx.check().map_err(Failure::Ended)?;
    let mut cmd = Command::new(path);
    cmd.args(args).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
    if let Some(env) = env {
        cmd.env_clear().envs(env);
    }
    // A session of its own is also a group of processes. A session without a terminal makes a read from /dev/tty fail at once; in a plain
    // group of the background it would wait for ever.
    // SAFETY: setsid is one of the calls that are allowed between fork and exec.
    unsafe {
        cmd.pre_exec(|| if libc::setsid() < 0 { Err(std::io::Error::last_os_error()) } else { Ok(()) });
    }
    let mut child = cmd.spawn().map_err(|e| Failure::Start(format!("start {path}: {}", files::words(&e))))?;
    let group = -(child.id() as libc::pid_t);
    let (send, events) = channel();
    let output = Arc::new(Mutex::new(Vec::new()));
    // A process that the program left behind can keep the output open. So the threads are not waited for.
    if let Some(mut to) = child.stdin.take() {
        let input = input.to_vec();
        std::thread::spawn(move || {
            let _ = to.write_all(&input);
        });
    }
    if let Some(mut from) = child.stdout.take() {
        let (send, output) = (send.clone(), output.clone());
        std::thread::spawn(move || {
            let mut part = [0; 4096];
            while let Ok(n @ 1..) = from.read(&mut part) {
                let mut all = output.lock().unwrap_or_else(|e| e.into_inner());
                if all.len() + n > MAX_OUTPUT {
                    let _ = send.send(Event::TooMuch);
                    return;
                }
                all.extend_from_slice(&part[..n]);
            }
            let _ = send.send(Event::Closed);
        });
    }
    std::thread::spawn(move || {
        let _ = send.send(Event::Exit(child.wait()));
    });
    // SAFETY: the group is the one of the child, which is not waited for yet.
    let stop = || unsafe { libc::kill(group, libc::SIGKILL) };
    let mut closed = false;
    let status = loop {
        match ctx.receive(&events) {
            Ok(Some(Event::Exit(Ok(status)))) => break status,
            Ok(Some(Event::Closed)) => closed = true,
            Ok(Some(Event::TooMuch)) => {
                stop();
                return Err(Failure::TooMuch);
            }
            Ok(Some(Event::Exit(Err(e)))) => return Err(Failure::Start(files::words(&e))),
            Ok(None) => return Err(Failure::Start("it was lost".into())),
            Err(end) => {
                stop();
                return Err(Failure::Ended(end));
            }
        }
    };
    let until = Instant::now() + Duration::from_secs(1);
    while !closed {
        match events.recv_timeout(until.saturating_duration_since(Instant::now())) {
            Ok(Event::TooMuch) => return Err(Failure::TooMuch),
            Ok(Event::Closed) | Err(RecvTimeoutError::Timeout | RecvTimeoutError::Disconnected) => closed = true,
            Ok(Event::Exit(_)) => {}
        }
    }
    let out = output.lock().unwrap_or_else(|e| e.into_inner()).clone();
    if status.success() {
        Ok(out)
    } else {
        Err(Failure::Status(status, out))
    }
}
