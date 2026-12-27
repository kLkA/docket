use crate::{refuse, Call};
use docket_base::http::Response;
use docket_base::text::or;
use docket_base::{Code, Refusal};

pub(crate) const CHECK_TOKEN: &str = "check that the whole token is stored, that it did not expire and that nobody deleted it; or make a new one under Settings, API Tokens";
pub(crate) const READ_AGAIN: &str = "read the issue; write again only if the change is not there";

// The numbers of errors that docket treats in a way of their own; see https://vikunja.io/docs/errors.
const ARCHIVED: i64 = 3008;
const RELATION_EXISTS: i64 = 4008;
pub(crate) const FILE_TOO_LARGE: i64 = 4012;
const BUCKET_FULL: i64 = 10004;

/// Turns an answer into a refusal, or returns None for a success.
pub(crate) fn explain(r: &Call, resp: &Response) -> Option<Refusal> {
    if resp.status < 300 {
        return None;
    }
    // An answer of a proxy has another form, and then the status alone counts.
    let e = resp.json().unwrap_or_default();
    let number = e.get("code").int().unwrap_or(0);
    let mut text = or(e.get("detail").text(), e.get("message").text()).to_string();
    for x in e.get("errors").list() {
        let place = x.get("location").text();
        text += &format!("; {}: {}", place.strip_prefix("body.").unwrap_or(place), x.get("message").text());
    }
    let text = text.strip_prefix("; ").unwrap_or(&text);
    let with = |s: &str| if text.is_empty() { s.to_string() } else { format!("{s}: {text}") };
    let say = |code: Code, cause: &str, next: &str| {
        let mut x = refuse(code, &r.request.tried, cause, next);
        x.http_status = resp.status;
        if number != 0 {
            x.service_code = number.to_string();
        }
        x
    };
    let wait = |mut x: Refusal| {
        x.retry_after_seconds = resp.retry_after();
        x
    };
    match number {
        ARCHIVED => return Some(say(Code::NoAccess, "the project is archived, so nothing in it can change", "take the project out of the archive in the browser")),
        RELATION_EXISTS => return Some(say(Code::Conflict, "the link is there already", "there is nothing to do")),
        FILE_TOO_LARGE => return Some(say(Code::TooLarge, "the file is larger than the server allows", "make the file smaller")),
        BUCKET_FULL => return Some(say(Code::Conflict, "the column is full: it has a limit for the number of tasks", "move another task out of it first")),
        _ => {}
    }
    Some(match resp.status {
        401 => say(Code::TokenRejected, "Vikunja did not accept the token, and it does not say why: wrong, cut, deleted or expired", CHECK_TOKEN),
        403 | 404 if !r.about.is_empty() => {
            let cause = format!("{} does not exist, or this account may not see it", r.about);
            say(Code::NotVisibleOrNotFound, &cause, "check the key; then ask the owner of the project to share it with this account")
        }
        403 => say(Code::NoAccess, &with("Vikunja knows the account and does not allow this call"), "ask the owner of the project"),
        404 => say(Code::ServiceRefused, &with("Vikunja did not find this"), "check the address of the server; docket needs Vikunja 2.9 or later"),
        409 => say(Code::Conflict, &with("the present state does not allow the change"), "read the issue, then make a new plan"),
        429 => wait(say(Code::RateLimited, "too many calls", "wait, then make the same call")),
        413 => say(Code::TooLarge, "the input is larger than the server allows", "make the input smaller"),
        400 | 412 | 422 => say(Code::InvalidInput, &with("Vikunja does not accept the input"), "correct the input"),
        s if s >= 500 && r.request.write => say(Code::OutcomeUnknown, &format!("Vikunja failed during the write ({s})"), READ_AGAIN),
        s if s >= 500 => wait(say(Code::ServiceUnavailable, &format!("Vikunja failed on its side ({s})"), "try again later")),
        s => say(Code::ServiceRefused, &with(&format!("Vikunja answered with the status {s}")), "look for this status in the documentation of the call"),
    })
}
