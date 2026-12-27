//! A service without a network, and a small server for one that needs an address.

use super::{Failure, Headers, Response, Transport, Why, Wire};
use crate::ctx::{Ctx, End};
use crate::json::Value;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

/// Answers a request, as a service does.
pub trait Handler: Send + Sync {
    fn handle(&self, r: &Wire) -> Response;
}

impl<F: Fn(&Wire) -> Response + Send + Sync> Handler for F {
    fn handle(&self, r: &Wire) -> Response {
        self(r)
    }
}

impl Response {
    /// An answer with a status and no body.
    pub fn status(status: u16) -> Response {
        Response { status, ..Response::default() }
    }

    /// An answer with JSON.
    pub fn of(status: u16, body: &Value) -> Response {
        let headers = Headers(vec![("Content-Type".into(), "application/json".into())]);
        Response { status, headers, body: (body.encode() + "\n").into_bytes() }
    }

    /// The same answer with one more header.
    pub fn with(mut self, name: &str, value: &str) -> Response {
        self.headers.set(name, value);
        self
    }
}

/// Takes a handler in place of the network.
pub struct Fake(pub Arc<dyn Handler>);

impl Transport for Fake {
    fn send(&self, ctx: &Ctx, r: &Wire) -> Result<Response, Failure> {
        match ctx.end() {
            Some(End::Cancelled) => Err(Failure { sent: false, why: Why::Cancelled }),
            Some(End::TimedOut) => Err(Failure { sent: false, why: Why::TimedOut }),
            None => Ok(self.0.handle(r)),
        }
    }
}

/// A connection that can lose the answer after the service has done the work. It loses nothing before [`LoseAnswers::start`].
pub struct LoseAnswers {
    inner: Arc<dyn Transport>,
    when: fn(&Wire) -> bool,
    on: AtomicBool,
}

impl LoseAnswers {
    /// `when` says for which requests the answer is lost.
    pub fn new(inner: Arc<dyn Transport>, when: fn(&Wire) -> bool) -> Arc<LoseAnswers> {
        Arc::new(LoseAnswers { inner, when, on: AtomicBool::new(false) })
    }

    pub fn start(&self) {
        self.on.store(true, Ordering::SeqCst);
    }
}

impl Transport for LoseAnswers {
    fn send(&self, ctx: &Ctx, r: &Wire) -> Result<Response, Failure> {
        let out = self.inner.send(ctx, r)?;
        if self.on.load(Ordering::SeqCst) && (self.when)(r) {
            return Err(Failure { sent: true, why: Why::Failed("connection reset".into()) });
        }
        Ok(out)
    }
}

/// A server on this computer. It ends with the value.
pub struct Server {
    /// The address, such as `http://127.0.0.1:50000`.
    pub url: String,
    stop: Arc<AtomicBool>,
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        let _ = TcpStream::connect(self.url.trim_start_matches("http://"));
    }
}

/// Gives a handler an address of its own.
pub fn serve(handler: Arc<dyn Handler>) -> Server {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a free port");
    let url = format!("http://{}", listener.local_addr().expect("the address of the port"));
    let stop = Arc::new(AtomicBool::new(false));
    let (stopped, origin) = (stop.clone(), url.clone());
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            if stopped.load(Ordering::SeqCst) {
                return;
            }
            let Ok(stream) = stream else { continue };
            let (handler, origin) = (handler.clone(), origin.clone());
            std::thread::spawn(move || {
                let _ = talk(&stream, &*handler, &origin);
            });
        }
    });
    Server { url, stop }
}

/// Answers one request and closes the connection.
fn talk(stream: &TcpStream, handler: &dyn Handler, origin: &str) -> std::io::Result<()> {
    let mut from = BufReader::new(stream);
    let mut line = String::new();
    from.read_line(&mut line)?;
    let mut words = line.split_whitespace();
    let (Some(method), Some(target)) = (words.next(), words.next()) else { return Ok(()) };
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    let mut r = Wire { method: method.into(), origin: origin.into(), path: path.into(), query: query.into(), ..Wire::default() };
    loop {
        line.clear();
        from.read_line(&mut line)?;
        let Some((k, v)) = line.trim_end().split_once(':') else { break };
        r.headers.0.push((k.into(), v.trim().into()));
    }
    if r.headers.get("Transfer-Encoding").eq_ignore_ascii_case("chunked") {
        loop {
            line.clear();
            from.read_line(&mut line)?;
            let size = usize::from_str_radix(line.trim(), 16).unwrap_or(0);
            let mut part = vec![0; size + 2];
            from.read_exact(&mut part)?;
            if size == 0 {
                break;
            }
            r.body.extend_from_slice(&part[..size]);
        }
    } else {
        r.body = vec![0; r.headers.get("Content-Length").parse().unwrap_or(0)];
        from.read_exact(&mut r.body)?;
    }
    let out = handler.handle(&r);
    let mut head = format!("HTTP/1.1 {} Status\r\nConnection: close\r\n", out.status);
    for (k, v) in &out.headers.0 {
        head += &format!("{k}: {v}\r\n");
    }
    if out.status != 204 {
        head += &format!("Content-Length: {}\r\n", out.body.len());
    }
    let mut to = stream;
    to.write_all((head + "\r\n").as_bytes())?;
    if out.status != 204 {
        to.write_all(&out.body)?;
    }
    to.flush()
}
