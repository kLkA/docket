//! One HTTP call to a service. Every failure of the transport becomes a refusal. The answer of the service, also a 4xx, goes back to the
//! caller, because only the client of that service knows what it means.

#[cfg(feature = "fake")]
mod fake;
mod trace;
mod wire;

#[cfg(feature = "fake")]
pub use fake::{serve, Fake, Handler, LoseAnswers, Server};
pub use trace::{Trace, Tracer};
pub use wire::Network;

use crate::ctx::{Ctx, End};
use crate::hash;
use crate::json::{self, Mismatch, Value};
use crate::refusal::{refuse, Code, Refusal, Result};
use crate::secret::{Secret, TokenSource};
use crate::time::Time;
use crate::url::{self, Url, Values};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// The limit of one call.
pub const TIMEOUT: Duration = Duration::from_secs(30);
/// The largest answer in bytes.
pub const MAX_BODY: usize = 16 << 20;
/// The length of the shortest token. A shorter text is in many answers by chance, and to remove it there would destroy them.
const MIN_TOKEN: usize = 8;

/// Names and values of a header. The case of a name does not count.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Headers(pub Vec<(String, String)>);

impl Headers {
    /// The first value of a name, or "".
    pub fn get(&self, name: &str) -> &str {
        self.0.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)).map_or("", |(_, v)| v)
    }

    /// Gives a name one value.
    pub fn set(&mut self, name: &str, value: impl Into<String>) {
        self.0.retain(|(n, _)| !n.eq_ignore_ascii_case(name));
        self.0.push((name.to_string(), value.into()));
    }
}

/// How the token goes into a request.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Sign {
    /// `Authorization: Bearer <token>`
    #[default]
    Bearer,
    /// `Authorization: Basic ...` with this user name.
    Basic(String),
    /// `Authorization: <token>`
    Plain,
}

/// Describes a client.
#[derive(Clone, Default)]
pub struct Config {
    /// The name of the service in a refusal.
    pub service: String,
    /// The start of every address, such as `https://example.com`.
    pub address: String,
    /// The token is read before the first call and then kept. None makes calls without a token. The token and the value of the header
    /// `Authorization` are removed from every error text and from every answer, also from its headers. So a token with fewer than 8
    /// characters is refused.
    pub token: Option<TokenSource>,
    pub sign: Sign,
    /// It is called after each request, for a person who looks for an error.
    pub trace: Option<Tracer>,
    /// Replaces the network, for example with a fake service.
    pub transport: Option<Arc<dyn Transport>>,
}

/// The body of a request.
#[derive(Clone, Debug, Default)]
pub enum Body {
    #[default]
    None,
    Json(Value),
    Form(Values),
    /// Other bytes. They need their `Content-Type` in the headers.
    Bytes(Vec<u8>),
}

/// One call.
#[derive(Clone, Debug, Default)]
pub struct Request {
    /// The action in words, for the refusal.
    pub tried: String,
    pub method: &'static str,
    /// It is added to the address of the client. The caller escapes the parts of it, see [`url::escape_path`].
    pub path: String,
    pub query: Values,
    pub body: Body,
    pub headers: Vec<(String, String)>,
    /// The call changes something. When it gets no answer, the refusal is `OutcomeUnknown` and not `Network`.
    pub write: bool,
}

/// The whole answer of the service, with any status.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Response {
    pub status: u16,
    pub headers: Headers,
    pub body: Vec<u8>,
}

impl Response {
    pub fn json(&self) -> std::result::Result<Value, Mismatch> {
        json::parse_bytes(&self.body)
    }

    /// The seconds of the header `Retry-After`, or zero.
    pub fn retry_after(&self) -> i64 {
        let v = self.headers.get("Retry-After").trim();
        match v.parse::<i64>() {
            Ok(n) => n.max(0),
            Err(_) => Time::parse_http(v).map_or(0, |at| (at.since(Time::now()).saturating_add(500_000_000) / 1_000_000_000).max(0)),
        }
    }
}

/// A request as it leaves the program. A fake service reads it.
#[derive(Clone, Debug, Default)]
pub struct Wire {
    pub method: String,
    /// Scheme, server and port.
    pub origin: String,
    /// The path as it is sent, with codes.
    pub path: String,
    /// The query as it is sent, without the question mark.
    pub query: String,
    pub headers: Headers,
    pub body: Vec<u8>,
}

impl Wire {
    /// The path without codes.
    pub fn plain_path(&self) -> String {
        url::unescape(&self.path).unwrap_or_default()
    }

    /// The first value of a parameter, or "".
    pub fn param(&self, name: &str) -> String {
        url::decode(&self.query).get(name).and_then(|v| v.first()).cloned().unwrap_or_default()
    }

    /// The body as JSON, or null.
    pub fn json(&self) -> Value {
        json::parse_bytes(&self.body).unwrap_or_default()
    }

    /// User name and password of the header `Authorization`.
    pub fn basic(&self) -> Option<(String, String)> {
        let raw = hash::from_base64(self.headers.get("Authorization").strip_prefix("Basic ")?)?;
        let text = String::from_utf8(raw).ok()?;
        text.split_once(':').map(|(u, p)| (u.to_string(), p.to_string()))
    }

    /// The token of `Authorization: Bearer`, or "".
    pub fn bearer(&self) -> &str {
        self.headers.get("Authorization").strip_prefix("Bearer ").unwrap_or("")
    }
}

/// Why no whole answer came.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Failure {
    /// The request had left the program, so the service can have it.
    pub sent: bool,
    pub why: Why,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Why {
    TimedOut,
    Cancelled,
    TooBig,
    Failed(String),
}

/// Carries a request to a service.
pub trait Transport: Send + Sync {
    fn send(&self, ctx: &Ctx, r: &Wire) -> std::result::Result<Response, Failure>;
}

/// Calls one service.
pub struct Client {
    service: String,
    base: Url,
    transport: Arc<dyn Transport>,
    source: Option<TokenSource>,
    sign: Sign,
    trace: Option<Tracer>,
    token: Mutex<Option<Secret>>,
}

/// The largest number of redirects of one call.
const MAX_REDIRECTS: usize = 5;

impl Client {
    /// Checks the address. Plain http is allowed only for this computer, because the token would travel open.
    pub fn new(c: Config) -> Result<Client> {
        let bad = |tried: String, cause: &str, next: &str| refuse(Code::InvalidInput, tried, cause, next).of(&c.service);
        let full = |u: &Url| !u.name().is_empty() && u.user.is_none() && matches!(u.scheme.as_str(), "https" | "http");
        let Some(base) = Url::parse(&c.address).filter(full) else {
            return Err(bad("use the address of the service".into(), "the address is not a full https address without a user name", "give an address such as https://example.com").into());
        };
        if base.scheme == "http" && !base.is_local() {
            return Err(bad(format!("use the address {}", c.address), "plain http would send the token open", "use https").into());
        }
        let transport = c.transport.unwrap_or_else(|| Arc::new(Network::new(base.is_local())));
        Ok(Client { service: c.service, base, transport, source: c.token, sign: c.sign, trace: c.trace, token: Mutex::new(None) })
    }

    /// Makes the call. The error is always a refusal, and it means that no whole answer came. An answer with any status, also 4xx and 5xx,
    /// is a [`Response`] and no error, so read the status first.
    pub fn call(&self, ctx: &Ctx, r: &Request) -> Result<Response> {
        let mut secrets = vec![self.secret(ctx)?];
        let start = Instant::now();
        let out = self.exchange(ctx, r, &mut secrets);
        if let Some(show) = &self.trace {
            show(&Trace::of(r, scrub(&r.path, &secrets), start.elapsed(), &out));
        }
        out.map_err(Into::into)
    }

    #[allow(clippy::result_large_err)] // the trace reads the refusal before it goes into its box
    fn exchange(&self, ctx: &Ctx, r: &Request, secrets: &mut Vec<Secret>) -> std::result::Result<Response, Refusal> {
        let (body, kind) = match &r.body {
            Body::None => (vec![], ""),
            Body::Json(v) => (v.encode().into_bytes(), "application/json; charset=utf-8"),
            Body::Form(v) => (url::encode(v).into_bytes(), "application/x-www-form-urlencoded"),
            Body::Bytes(b) => (b.clone(), ""),
        };
        let path = self.base.sent_path().trim_end_matches('/').to_string() + &r.path;
        let Some(target) = Url::parse(&path).filter(|u| u.host.is_empty()) else {
            return Err(self.refuse(secrets, Code::InvalidInput, r, "the input does not make a valid address", "correct the input"));
        };
        let mut wire = Wire { method: r.method.into(), origin: self.base.origin(), path: target.sent_path(), query: url::encode(&r.query), headers: Headers(r.headers.clone()), body };
        if wire.path.is_empty() {
            wire.path = "/".into();
        }
        wire.headers.set("Accept", "application/json");
        if !kind.is_empty() {
            wire.headers.set("Content-Type", kind);
        }
        if !secrets[0].is_empty() {
            let token = secrets[0].reveal();
            let value = match &self.sign {
                Sign::Bearer => format!("Bearer {token}"),
                Sign::Basic(user) => format!("Basic {}", hash::to_base64(format!("{user}:{token}").as_bytes())),
                Sign::Plain => token.to_string(),
            };
            // The header can hold the token in another form, for example with a user name in base64.
            if let Some((_, form)) = value.split_once(' ').filter(|(_, v)| v.len() >= MIN_TOKEN) {
                secrets.push(Secret::new(form));
            }
            wire.headers.set("Authorization", value);
        }
        let mut n = 0;
        loop {
            let mut out = self.transport.send(&ctx.with_timeout(TIMEOUT), &wire).map_err(|e| self.silent(secrets, ctx, r, e))?;
            let to = out.headers.get("Location").to_string();
            if matches!(out.status, 301 | 302 | 303 | 307 | 308) && !to.is_empty() {
                let Some((path, query)) = self.redirect(&wire, &to).filter(|_| r.method == "GET" && n < MAX_REDIRECTS) else {
                    return Err(self.refuse(secrets, Code::ServiceRefused, r, "the service sent the call to another address, and the token does not go there", "check the address of the service"));
                };
                (wire.path, wire.query) = (path, query);
                n += 1;
                continue;
            }
            for (_, v) in &mut out.headers.0 {
                *v = scrub(v, secrets);
            }
            out.body = scrub_bytes(out.body, secrets);
            return Ok(out);
        }
    }

    /// The path and the query of a redirect on the same server.
    fn redirect(&self, from: &Wire, to: &str) -> Option<(String, String)> {
        let to = Url::parse(to)?;
        let whole = !to.scheme.is_empty() || !to.host.is_empty();
        if whole && (to.host != self.base.host || !to.scheme.is_empty() && to.scheme != self.base.scheme) {
            return None;
        }
        let path = match to.sent_path() {
            p if p.is_empty() && whole => "/".into(),
            p if p.is_empty() => from.path.clone(),
            p if p.starts_with('/') => p,
            p => format!("{}/{p}", from.path.rsplit_once('/').map_or("", |(folder, _)| folder)),
        };
        Some((path, to.query.unwrap_or_default()))
    }

    /// Reads the token once. A failure is not kept, so the next call tries again.
    fn secret(&self, ctx: &Ctx) -> Result<Secret> {
        let mut kept = self.token.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(t) = &*kept {
            return Ok(t.clone());
        }
        let Some(source) = &self.source else { return Ok(Secret::default()) };
        let token = source(ctx).map_err(|e| match e.refusal() {
            Some(r) => r.clone().of(&self.service),
            // The text of an unknown error can hold a secret.
            None => refuse(Code::TokenMissing, "get the token", "the source of the token failed", "correct the source of the token").of(&self.service),
        })?;
        if token.has_control() {
            let cause = "the token has a line break or another control character, so it is not one token";
            return Err(refuse(Code::InvalidInput, "get the token", cause, "check what the source of the token gives").of(&self.service).into());
        }
        if token.reveal().len() < MIN_TOKEN {
            let cause = format!("the token has fewer than {MIN_TOKEN} characters, so it is not a whole token");
            return Err(refuse(Code::InvalidInput, "get the token", cause, "check what the source of the token gives").of(&self.service).into());
        }
        *kept = Some(token.clone());
        Ok(token)
    }

    /// The refusal for a call that got no whole answer.
    fn silent(&self, secrets: &[Secret], ctx: &Ctx, r: &Request, e: Failure) -> Refusal {
        let why = match (e.why, ctx.end()) {
            (Why::TooBig, _) => {
                let code = if r.write { Code::OutcomeUnknown } else { Code::TooLarge };
                return self.refuse(secrets, code, r, format!("the answer is larger than {} MB", MAX_BODY >> 20), "ask for less");
            }
            (_, Some(End::Cancelled)) | (Why::Cancelled, _) => End::Cancelled.to_string(),
            (Why::TimedOut, _) => "no answer in time".into(),
            (Why::Failed(s), _) => s,
        };
        if r.write && e.sent {
            let cause = format!("the write was sent, and then the answer did not arrive: {why}");
            return self.refuse(secrets, Code::OutcomeUnknown, r, cause, "read the target; send again only if the write is not there");
        }
        self.refuse(secrets, Code::Network, r, why, format!("check the network and the address {}", self.base.origin()))
    }

    fn refuse(&self, secrets: &[Secret], code: Code, r: &Request, cause: impl AsRef<str>, next: impl Into<String>) -> Refusal {
        refuse(code, scrub(&r.tried, secrets), scrub(cause.as_ref(), secrets), next).of(&self.service)
    }
}

fn scrub(s: &str, secrets: &[Secret]) -> String {
    secrets.iter().fold(s.to_string(), |s, k| k.scrub(&s))
}

/// Replaces the secrets in bytes that can be no text.
fn scrub_bytes(mut raw: Vec<u8>, secrets: &[Secret]) -> Vec<u8> {
    for k in secrets.iter().map(|k| k.reveal().as_bytes()).filter(|k| !k.is_empty()) {
        let mut out = Vec::with_capacity(raw.len());
        let mut at = 0;
        while at < raw.len() {
            if raw[at] == k[0] && raw[at..].starts_with(k) {
                out.extend_from_slice(b"[secret]");
                at += k.len();
            } else {
                out.push(raw[at]);
                at += 1;
            }
        }
        raw = out;
    }
    raw
}

#[cfg(test)]
mod tests;
