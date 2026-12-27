//! What the errors of Linear mean.

use crate::{refusal, Operation};
use docket_base::http::Response;
use docket_base::json::Value as Json;
use docket_base::text::{lower, or, same_letters};
use docket_base::{Code, Refusal, Time};

pub(crate) const CHECK_TOKEN: &str = "check that the whole key is stored and that nobody deleted it; or make a new one in Linear under Settings, Account, Security & access";
pub(crate) const READ_AGAIN: &str = "read the issue; write again only if the change is not there";

/// The body of every answer.
pub(crate) struct Answer {
    pub(crate) data: Json,
    errors: Vec<Problem>,
    /// The body has another form.
    bad: bool,
}

/// One entry of the list "errors". The documentation of the API names only the code RATELIMITED. The types come from the public source of the
/// SDK of Linear (packages/sdk/src/error.ts).
#[derive(Default)]
struct Problem {
    message: String,
    /// The error belongs to a field of the operation.
    placed: bool,
    code: String,
    kind: String,
    user: bool,
    text: String,
}

// The types of an error, in small letters.
const LIMITED: &str = "ratelimited";
const TOKEN: &str = "authentication error";
const FORBIDDEN: &str = "forbidden";
const PLAN: &str = "feature not accessible";
const USAGE: &str = "usage limit exceeded";
const INPUT: &str = "invalid input";
const USER: &str = "user error";
const GRAPHQL: &str = "graphql error";
const INTERNAL: &str = "internal error";
const NETWORK: &str = "network error";
const BOOTSTRAP: &str = "bootstrap error";
const LOCK: &str = "lock timeout";

impl Answer {
    pub(crate) fn read(resp: &Response) -> Answer {
        let Ok(body) = resp.json() else { return Answer { data: Json::Null, errors: vec![], bad: true } };
        let bad = body.object().is_err() || body.read_object("data").is_err() || body.read_list("errors").is_err();
        let mut out = Answer { data: body.get("data").clone(), errors: vec![], bad };
        for e in body.get("errors").list() {
            // A wrong part makes the answer bad, and the other parts can still explain it.
            let more = e.get("extensions");
            let parts = [e.read_str("message"), more.read_str("code"), more.read_str("type"), more.read_str("userPresentableMessage")];
            out.bad |= parts.iter().any(|p| p.is_err()) || e.read_list("path").is_err() || more.read_bool("userError").is_err();
            let [message, code, kind, text] = parts.map(|p| p.unwrap_or_default());
            out.errors.push(Problem { message, placed: !e.get("path").list().is_empty(), code, kind, user: more.get("userError").bool() == Some(true), text });
        }
        out
    }
}

impl Problem {
    fn kind(&self) -> String {
        if same_letters(&self.code, LIMITED) {
            return LIMITED.into();
        }
        if self.kind.is_empty() && self.user {
            return USER.into();
        }
        lower(&self.kind)
    }
}

/// Turns an answer into a refusal, or gives None for a success. An error comes with the status 200 too, so the list "errors" is read before the
/// status.
pub(crate) fn explain(o: &Operation, field: &str, resp: &Response, a: &Answer) -> Option<Refusal> {
    let (s, writes) = (resp.status, o.writes());
    let success = a.data.get(field).get("success").bool();
    if a.errors.is_empty() && !a.bad && s < 300 {
        if !writes || success != Some(false) {
            return None;
        }
        let mut x = refusal(Code::ServiceRefused, &o.tried, "Linear did not make the change, and it gives no reason", "check the values and the rights of this account in the team");
        x.http_status = s;
        return Some(x);
    }
    if !a.errors.is_empty() && writes && success == Some(true) {
        return None; // the change is made, and only a part of the answer is missing
    }
    // A limit or a wrong token explains the other errors.
    let none = Problem::default();
    let p = a.errors.iter().find(|p| matches!(p.kind().as_str(), LIMITED | TOKEN)).or(a.errors.first()).unwrap_or(&none);
    let kind = p.kind();
    let kind = kind.as_str();
    let text = or(&p.text, &p.message).trim();
    let say = |code: Code, cause: &str, next: &str| {
        let cause = if text.is_empty() { cause.to_string() } else { format!("{cause}: {text}") };
        let mut x = refusal(code, &o.tried, cause, next);
        (x.http_status, x.service_code) = (s, or(&p.code, &p.kind).into());
        Some(x)
    };
    let unclear = matches!(kind, "other" | "unknown");
    let broken = matches!(kind, INTERNAL | NETWORK | BOOTSTRAP | LOCK);
    if kind == LIMITED || s == 429 {
        let mut x = say(Code::RateLimited, "too many calls", "wait, then make the same call")?;
        x.retry_after_seconds = wait(resp, Time::now());
        return Some(x);
    }
    if kind == TOKEN || kind.is_empty() && s == 401 {
        return say(Code::TokenRejected, "Linear did not accept the token", CHECK_TOKEN);
    }
    if !o.about.is_empty() && p.placed && (matches!(kind, FORBIDDEN | INPUT | USER | "") || unclear) {
        // The query was read, and then this object failed. Linear says that it fails when the object is missing or when the account cannot see it.
        let next = "check the key; then ask a member of the team to add this account, and check if the API key is limited to other teams";
        return say(Code::NotVisibleOrNotFound, &format!("{} does not exist, or this account may not see it", o.about), next);
    }
    if kind == FORBIDDEN || kind.is_empty() && s == 403 {
        return say(Code::NoAccess, "Linear knows the account and does not allow this call", "check the permissions of the API key, and the role of the account in the team");
    }
    if matches!(kind, PLAN | USAGE) {
        return say(Code::ServiceRefused, "the workspace may not use this, or it is at a limit of its plan", "ask an admin of the workspace");
    }
    if matches!(kind, INPUT | USER) || o.input && (kind == GRAPHQL || kind.is_empty() && s < 500 && !text.is_empty()) {
        return say(Code::InvalidInput, "Linear does not accept the input", "correct the input");
    }
    if writes && (s >= 500 || a.bad || broken || unclear || kind.is_empty() && p.placed) {
        return say(Code::OutcomeUnknown, "Linear failed during the write", READ_AGAIN);
    }
    if s >= 500 || a.bad || broken {
        let mut x = say(Code::ServiceUnavailable, "Linear failed on its side", "try again later")?;
        x.retry_after_seconds = resp.retry_after();
        return Some(x);
    }
    say(Code::ServiceRefused, &format!("Linear refused the call (status {s})"), "the API can have changed since this version of docket; look for a newer one")
}

/// The seconds until the next call can work: `Retry-After`, or else the reset time of a limit that is used up.
fn wait(resp: &Response, now: Time) -> i64 {
    let n = resp.retry_after();
    if n > 0 {
        return n;
    }
    let mut out = 0;
    for name in ["Requests", "Endpoint-Requests", "Complexity"] {
        let left = resp.headers.get(&format!("X-RateLimit-{name}-Remaining")).parse::<f64>();
        let reset = resp.headers.get(&format!("X-RateLimit-{name}-Reset")).parse::<i64>(); // milliseconds
        if let (Ok(left), Ok(reset)) = (left, reset) {
            if left <= 0.0 {
                let now = now.seconds.saturating_mul(1000).saturating_add((now.nanos / 1_000_000).into());
                out = out.max(reset.saturating_sub(now).saturating_add(999) / 1000);
            }
        }
    }
    out
}
