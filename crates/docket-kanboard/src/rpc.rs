//! The form of the calls.

use crate::{refuse, Service, SERVICE};
use docket_base::http::{Body, Request};
use docket_base::json::{map, Mismatch, Value};
use docket_base::{Code, Ctx, Error, Result};

/// One procedure.
pub(crate) struct Call {
    method: &'static str,
    params: Value,
    /// What a refused access is about.
    about: String,
}

pub(crate) fn call(method: &'static str, params: Value) -> Call {
    Call { method, params, about: String::new() }
}

impl Call {
    pub(crate) fn about(mut self, about: impl Into<String>) -> Call {
        self.about = about.into();
        self
    }

    fn reads(&self) -> bool {
        self.method.starts_with("get") || self.method.starts_with("search")
    }
}

const READ_AGAIN: &str = "read the issue; write again only if the change is not there";
pub(crate) const CHECK_TOKEN: &str = "check the user name and the token; make a new token under My profile, API. After several wrong tries Kanboard locks the account for some minutes";
const VERSION: &str = "docket needs Kanboard 1.2.60 or later";

/// The results of the calls of one request.
pub(crate) struct Answers {
    tried: String,
    status: u16,
    write: bool,
    /// The method and its result. None says that the answer had none, and that is no empty result.
    results: std::vec::IntoIter<(&'static str, Option<Value>)>,
}

pub(crate) type Read<T> = std::result::Result<T, Mismatch>;

impl Answers {
    /// Reads the next result. An empty one has another type, false for no object and [] for no names, and gives the empty value.
    pub(crate) fn read<T: Default>(&mut self, form: impl FnOnce(&Value) -> Read<T>) -> Result<T> {
        // Without a call there is nothing to read.
        let Some((method, v)) = self.results.next() else { return Ok(T::default()) };
        if matches!(v, Some(Value::Null | Value::Bool(false))) {
            return Ok(T::default());
        }
        let out = v.as_ref().ok_or_else(|| Mismatch("there is no result".into())).and_then(form);
        out.or_else(|_| {
            if v == Some(Value::Array(vec![])) {
                return Ok(T::default());
            }
            let (code, next) = if self.write { (Code::OutcomeUnknown, READ_AGAIN) } else { (Code::ServiceUnavailable, VERSION) };
            let mut r = refuse(code, &self.tried, format!("the answer of {method} has another form than docket knows"), next);
            r.http_status = self.status;
            Err(r.into())
        })
    }
}

pub(crate) fn text(v: &Value) -> Read<String> {
    match v {
        Value::String(s) => Ok(s.clone()),
        _ => Err(Mismatch("this is not a text".into())),
    }
}

pub(crate) fn number(v: &Value) -> Read<i64> {
    v.int().ok_or_else(|| Mismatch("this is not a whole number".into()))
}

/// Reads a list whose entries have one form.
pub(crate) fn list<T>(form: impl Fn(&Value) -> Read<T>) -> impl FnOnce(&Value) -> Read<Vec<T>> {
    move |v| match v {
        Value::Array(all) => all.iter().map(form).collect(),
        _ => Err(Mismatch("this is not a list".into())),
    }
}

/// The answers of a body, and if the body is a single one. None means that this is no answer of the API.
fn answers(body: &[u8]) -> Option<(Vec<Value>, bool)> {
    let (all, one) = match docket_base::json::parse_bytes(body).ok()? {
        Value::Array(all) => (all, false),
        Value::Null => (vec![], false),
        v => (vec![v], true),
    };
    let good = |a: &Value| -> Read<()> {
        a.read_int("id")?;
        let e = a.read_object("error")?;
        e.read_int("code")?;
        e.read_str("message")?;
        Ok(())
    };
    all.iter().all(|a| good(a).is_ok()).then_some((all, one))
}

impl Service {
    /// Sends procedures as one request. A write is always alone.
    pub(crate) fn send(&self, ctx: &Ctx, tried: &str, calls: Vec<Call>) -> Result<Answers> {
        let write = calls.iter().any(|c| !c.reads());
        let mut out = Answers { tried: tried.into(), status: 0, write, results: vec![].into_iter() };
        if calls.is_empty() {
            return Ok(out);
        }
        if self.read_only && write {
            return Err(docket_core::read_only(SERVICE, tried));
        }
        let mut body = Vec::new();
        let mut r = Request { tried: tried.into(), method: "POST", path: "/jsonrpc.php".into(), write, ..Request::default() };
        for (i, c) in calls.iter().enumerate() {
            let mut x = map([("jsonrpc", "2.0".into()), ("id", (i + 1).into()), ("method", c.method.into())]);
            if !c.params.members().is_empty() {
                x.set("params", c.params.clone());
            }
            body.push(x);
            r.query.insert(c.method.into(), vec![String::new()]); // the server ignores the names, and a trace shows them
        }
        r.body = Body::Json(if body.len() == 1 { body.remove(0) } else { Value::Array(body) });
        let resp = self.api.call(ctx, &r)?;
        out.status = resp.status;
        let say = |code: Code, cause: &str, next: &str| -> Error {
            let mut r = refuse(code, tried, cause, next);
            r.http_status = resp.status;
            r.into()
        };
        match resp.status {
            401 => return Err(say(Code::TokenRejected, "Kanboard did not accept the user name and the token", CHECK_TOKEN)),
            429 => {
                let mut r = refuse(Code::RateLimited, tried, "too many calls", "wait, then make the same call");
                r.retry_after_seconds = resp.retry_after();
                return Err(r.into());
            }
            413 => return Err(say(Code::TooLarge, "the input is larger than the server allows", "make the input smaller")),
            n @ 500.. if write => return Err(say(Code::OutcomeUnknown, &format!("Kanboard failed during the write ({n})"), READ_AGAIN)),
            n @ 500.. => return Err(say(Code::ServiceUnavailable, &format!("Kanboard failed on its side ({n})"), "try again later")),
            404 => return Err(say(Code::ServiceRefused, "there is no API at this address", "give the address of the web page of Kanboard")),
            _ => {}
        }
        let Some((all, one)) = answers(&resp.body) else {
            let cause = "the answer is not an answer of the API";
            return Err(if write { say(Code::OutcomeUnknown, cause, READ_AGAIN) } else { say(Code::ServiceUnavailable, cause, "check the address of the server") });
        };
        let mut results = Vec::new();
        for (i, c) in calls.iter().enumerate() {
            let own = all.iter().find(|a| a.get("id").int() == Some(i as i64 + 1));
            // An error of a single call has no number.
            let Some(a) = own.or(all.first().filter(|_| one)) else {
                return Err(say(Code::ServiceUnavailable, &format!("the server gave no answer for {}", c.method), "try again later"));
            };
            let e = a.get("error");
            if !e.is_null() {
                return Err(match e.get("code").int().unwrap_or(0) {
                    403 if !c.about.is_empty() => say(
                        Code::NotVisibleOrNotFound,
                        &format!("{} does not exist, or this account may not see it; Kanboard gives the same answer for both", c.about),
                        "check the key; then ask a manager of the project to add this account",
                    ),
                    403 => say(Code::NoAccess, &format!("Kanboard does not allow this account to use {}", c.method), "ask an administrator of the server"),
                    401 => say(Code::TokenRejected, "Kanboard did not accept the user name and the token", CHECK_TOKEN),
                    code => {
                        let mut r = refuse(Code::ServiceRefused, tried, format!("Kanboard refused {}: {}", c.method, e.get("message").text()), VERSION);
                        r.service_code = code.to_string();
                        r.into()
                    }
                });
            }
            let result = a.members().iter().rev().find(|(k, _)| k == "result").map(|(_, v)| v.clone());
            if write && result == Some(Value::Bool(false)) {
                let next = "check the values and the rights of this account in the project; the log of the server can say more";
                return Err(refuse(Code::ServiceRefused, tried, "Kanboard did not make the change, and it gives no reason", next).into());
            }
            results.push((c.method, result));
        }
        out.results = results.into_iter();
        Ok(out)
    }
}
