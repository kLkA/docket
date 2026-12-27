use super::{Request, Response};
use crate::clean::line;
use crate::json::{record, some_list, some_number, Value};
use crate::refusal::{Code, Refusal, Retry};
use crate::text;
use std::fmt;
use std::sync::Arc;
use std::time::Duration;

/// Sees each request after it.
pub type Tracer = Arc<dyn Fn(&Trace) + Send + Sync>;

/// One request that was sent, or that could not be sent. It never holds the token, a header, a body or the value of a query. The path can
/// hold an id, such as the key of an object.
#[derive(Clone, Debug, PartialEq)]
pub struct Trace {
    pub method: String,
    /// The path of the request without the address of the service.
    pub path: String,
    /// The names of the parameters without their values.
    pub query: Vec<String>,
    /// Zero when no whole answer came. `code` says why.
    pub status: u16,
    pub code: Option<Code>,
    pub took: Duration,
    /// Says if the same request makes sense again, as far as the status alone tells it. It is None for a success. No request is sent a
    /// second time by itself.
    pub retry: Option<Retry>,
    /// The wait that the service gave.
    pub retry_after_seconds: i64,
}

impl Trace {
    pub(super) fn of(r: &Request, path: String, took: Duration, out: &Result<Response, Refusal>) -> Trace {
        let query = r.query.keys().cloned().collect();
        let mut t = Trace { method: r.method.into(), path, query, status: 0, code: None, took, retry: None, retry_after_seconds: 0 };
        match out {
            Err(e) => (t.code, t.retry) = (Some(e.code), Some(e.retry)),
            Ok(a) => {
                t.status = a.status;
                match a.status {
                    500.. if r.write => t.retry = Some(Retry::CheckFirst),
                    500.. | 429 => (t.retry, t.retry_after_seconds) = (Some(Retry::AfterWait), a.retry_after()),
                    400.. => t.retry = Some(Retry::AfterChange),
                    _ => {}
                }
            }
        }
        t
    }

    /// The same trace for a request where every answer is a good one, so that it says nothing about another try.
    pub fn without_advice(&self) -> Trace {
        Trace { retry: None, retry_after_seconds: 0, ..self.clone() }
    }

    pub fn millis(&self) -> i64 {
        self.took.as_millis() as i64
    }

    pub fn to_json(&self) -> Value {
        record([
            ("method", Some((&self.method).into())),
            ("path", Some((&self.path).into())),
            ("query", some_list(&self.query)),
            ("status", some_number(self.status.into())),
            ("code", self.code.map(|c| c.name().into())),
            ("took_ms", Some(self.millis().into())),
            ("retry", self.retry.map(|r| r.name().into())),
            ("retry_after_seconds", some_number(self.retry_after_seconds)),
        ])
    }
}

impl fmt::Display for Trace {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let mut s = format!("{} {}", self.method, self.path);
        if !self.query.is_empty() {
            s += &format!("?{}", self.query.join(","));
        }
        s += &match self.code {
            Some(c) if self.status == 0 => format!(" no answer ({c})"),
            _ => format!(" {}", self.status),
        };
        s += &format!(" {}", text::duration(self.millis() * 1_000_000));
        if let Some(r) = self.retry {
            s += &format!(" retry={}", r.name());
        }
        if self.retry_after_seconds > 0 {
            s += &format!(" wait={}s", self.retry_after_seconds);
        }
        f.write_str(&line(&s))
    }
}
