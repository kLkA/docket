//! The real network.

use super::{Failure, Headers, Response, Transport, Why, Wire, MAX_BODY, TIMEOUT};
use crate::ctx::{Ctx, End};
use crate::files;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::channel;
use std::sync::{Arc, OnceLock};
use ureq::tls::{RootCerts, TlsConfig};
use ureq::unversioned::resolver::DefaultResolver;
use ureq::unversioned::transport::{Buffers, ConnectionDetails, Connector, DefaultConnector, NextTimeout, Transport as Layer};
use ureq::{Agent, Proxy};

/// Calls over HTTP and HTTPS. The certificates are checked as the system does it.
pub struct Network {
    local: bool,
    parts: OnceLock<(Agent, Arc<AtomicBool>)>,
}

impl Network {
    /// A call to this computer never goes through a proxy.
    pub fn new(local: bool) -> Network {
        Network { local, parts: OnceLock::new() }
    }

    fn parts(&self) -> &(Agent, Arc<AtomicBool>) {
        self.parts.get_or_init(|| {
            #[allow(deprecated)] // the other provider needs a long build of C code
            let provider = Arc::new(rustls::crypto::ring::default_provider());
            let tls = TlsConfig::builder().root_certs(RootCerts::PlatformVerifier).unversioned_rustls_crypto_provider(provider).build();
            let config = Agent::config_builder()
                .http_status_as_error(false)
                .max_redirects(0)
                .timeout_global(Some(TIMEOUT))
                .user_agent(concat!("docket/", env!("CARGO_PKG_VERSION")))
                .proxy(if self.local { None } else { Proxy::try_from_env() })
                .tls_config(tls)
                .build();
            let sent = Arc::new(AtomicBool::new(false));
            (Agent::with_parts(config, DefaultConnector::default().chain(Watch(sent.clone())), DefaultResolver::default()), sent)
        })
    }
}

impl Transport for Network {
    fn send(&self, ctx: &Ctx, r: &Wire) -> Result<Response, Failure> {
        let (agent, sent) = self.parts();
        let mark = if r.query.is_empty() { "" } else { "?" };
        let mut build = ureq::http::Request::builder().method(r.method.as_str()).uri(format!("{}{}{mark}{}", r.origin, r.path, r.query));
        for (k, v) in &r.headers.0 {
            build = build.header(k, v);
        }
        let request = build.body(r.body.clone()).map_err(|_| Failure { sent: false, why: Why::Failed("the request cannot be built".into()) })?;
        // The flag belongs to the client. When two calls run at the same time it can only say "sent" too often, and that is the safe side.
        sent.store(false, Ordering::SeqCst);
        let (tell, answer) = channel();
        let agent = agent.clone();
        // The call has a thread of its own, so the end of the context stops the wait at once.
        std::thread::spawn(move || {
            let _ = tell.send(exchange(&agent, request));
        });
        let (answered, why) = match ctx.receive(&answer) {
            Ok(Some(Ok(a))) => return Ok(a),
            Ok(Some(Err(e))) => e,
            Ok(None) => (false, Why::Failed("the connection failed".into())),
            Err(End::TimedOut) => (false, Why::TimedOut),
            Err(End::Cancelled) => (false, Why::Cancelled),
        };
        Err(Failure { sent: answered || sent.load(Ordering::SeqCst), why })
    }
}

/// Makes one exchange. An error says if the answer had begun.
fn exchange(agent: &Agent, r: ureq::http::Request<Vec<u8>>) -> Result<Response, (bool, Why)> {
    let (parts, body) = r.into_parts();
    let out = if body.is_empty() && matches!(parts.method.as_str(), "GET" | "HEAD" | "DELETE") {
        agent.run(ureq::http::Request::from_parts(parts, ()))
    } else {
        agent.run(ureq::http::Request::from_parts(parts, body))
    };
    let mut out = out.map_err(|e| (false, why(&e)))?;
    let headers = out.headers().iter().map(|(k, v)| (k.to_string(), String::from_utf8_lossy(v.as_bytes()).into_owned())).collect();
    let status = out.status().as_u16();
    let body = out.body_mut().with_config().limit(MAX_BODY as u64 + 1).read_to_vec().map_err(|e| (true, why(&e)))?;
    if body.len() > MAX_BODY {
        return Err((true, Why::TooBig));
    }
    Ok(Response { status, headers: Headers(headers), body })
}

fn why(e: &ureq::Error) -> Why {
    match e {
        ureq::Error::Timeout(_) => Why::TimedOut,
        ureq::Error::BodyExceedsLimit(_) => Why::TooBig,
        ureq::Error::HostNotFound => Why::Failed("the name of the server is not known".into()),
        ureq::Error::ConnectionFailed => Why::Failed("the connection failed".into()),
        ureq::Error::Io(e) => Why::Failed(format!("the connection failed: {}", files::words(e))),
        // The text comes from the crate that reads the certificates of a Linux system.
        e if e.to_string().contains("No CA certificates") => Why::Failed("this system has no certificates to check a server with; install the package ca-certificates of the system".into()),
        ureq::Error::Rustls(e) => Why::Failed(format!("the connection failed: {e}")),
        // The text of another error can hold the address with the values of its query.
        _ => Why::Failed("the connection failed".into()),
    }
}

/// Notes that the first byte of a request goes out.
#[derive(Debug)]
struct Watch(Arc<AtomicBool>);

impl<In: Layer> Connector<In> for Watch {
    type Out = Watched<In>;

    fn connect(&self, _: &ConnectionDetails, inner: Option<In>) -> Result<Option<Self::Out>, ureq::Error> {
        Ok(inner.map(|inner| Watched { inner, sent: self.0.clone() }))
    }
}

#[derive(Debug)]
struct Watched<In> {
    inner: In,
    sent: Arc<AtomicBool>,
}

impl<In: Layer> Layer for Watched<In> {
    fn buffers(&mut self) -> &mut dyn Buffers {
        self.inner.buffers()
    }

    fn transmit_output(&mut self, amount: usize, timeout: NextTimeout) -> Result<(), ureq::Error> {
        self.sent.store(true, Ordering::SeqCst);
        self.inner.transmit_output(amount, timeout)
    }

    fn await_input(&mut self, timeout: NextTimeout) -> Result<bool, ureq::Error> {
        self.inner.await_input(timeout)
    }

    fn is_open(&mut self) -> bool {
        self.inner.is_open()
    }

    fn is_tls(&self) -> bool {
        self.inner.is_tls()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_system_without_certificates() {
        let e = ureq::Error::Rustls(rustls::Error::General("No CA certificates were loaded from the system".into()));
        assert!(matches!(why(&e), Why::Failed(s) if s.contains("ca-certificates")));
        let e = ureq::Error::BadUri("https://a.example/find?name=private".into());
        assert!(matches!(why(&e), Why::Failed(s) if !s.contains("private")));
        let e = ureq::Error::Rustls(rustls::Error::General("other".into()));
        assert!(matches!(why(&e), Why::Failed(s) if s.starts_with("the connection failed")));
    }
}
