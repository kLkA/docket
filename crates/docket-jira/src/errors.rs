use crate::{refused, Call, BROWSE};
use docket_base::http::Response;
use docket_base::json::Mismatch;
use docket_base::text::lower;
use docket_base::{Code, Refusal};

/// The next step after a login that failed. Jira does not say why, and a cut token is a cause that nobody sees.
pub const CHECK_TOKEN: &str =
    "check that the whole token is stored: the prompt of the macOS command security cuts it after 128 characters; then check that it belongs to this e-mail and did not expire, or make a new one";

const REJECTED: &str = "Jira did not accept the e-mail and the token, and it does not say why: wrong, cut, revoked or expired";

/// Turns an answer of Jira into a refusal, or gives None for a success.
pub fn explain(c: &Call, out: &Response, direct: bool) -> Option<Refusal> {
    let status = out.status;
    let say = |code, cause: &str, next: &str| Refusal { http_status: status, ..refused(code, &c.http.tried, cause, next) };
    // Jira can answer a failed login with 200 and an empty result, as if the call was anonymous. Only this header shows it, so it is read
    // before the status.
    let reason = out.headers.get("X-Seraph-LoginReason");
    if reason.contains("AUTHENTICATED_FAILED") || reason.contains("AUTHENTICATION_DENIED") {
        return Some(Refusal { service_code: reason.into(), ..say(Code::TokenRejected, REJECTED, CHECK_TOKEN) });
    }
    if status < 300 {
        return None;
    }
    let text = messages(out).unwrap_or_default();
    let with = |s: &str| if text.is_empty() { s.to_string() } else { format!("{s}: {text}") };
    Some(match status {
        401 if lower(&text).contains("scope") => {
            say(Code::MissingPermission, &with("the token has no scope for this call"), "make a token with the scope; the name here is the classic scope of the documentation")
                .missing(vec![c.scope.into()])
        }
        401 => {
            let more = if direct { "; a token with scopes works only with the API address https://api.atlassian.com/ex/jira/<cloud id>" } else { "" };
            say(Code::TokenRejected, REJECTED, &format!("{CHECK_TOKEN}{more}"))
        }
        403 => say(Code::NoAccess, &with("Jira knows the account and does not allow this call"), "ask an admin of the site; a rule for network addresses can also be the reason"),
        404 => match &c.gone {
            Some((cause, next)) => say(Code::NotVisibleOrNotFound, cause, next),
            None if !c.about.is_empty() => say(
                Code::NotVisibleOrNotFound,
                &format!("{} does not exist, or this account may not see it; Jira gives the same answer for both", c.about),
                &format!("check the key; then ask an admin of the project for the permission {BROWSE}"),
            ),
            None => say(Code::ServiceRefused, "Jira does not know this address", "check the address of the site"),
        },
        409 => say(Code::Conflict, &with("another change of the issue came at the same time"), "read the issue, then make a new plan"),
        429 => {
            let service_code = out.headers.get("RateLimit-Reason").to_string();
            let cause = if service_code == "jira-per-issue-on-write" { "too many writes to one issue" } else { "too many calls" };
            Refusal { retry_after_seconds: out.retry_after(), service_code, ..say(Code::RateLimited, cause, "wait, then make the same call") }
        }
        413 => say(
            Code::TooLarge,
            &with("a limit of Jira is reached: the size of the input, or the number of comments, links or attachments of the issue"),
            "make the input smaller, or remove old entries in the browser",
        ),
        400 => say(Code::InvalidInput, &with("Jira does not accept the input"), "correct the input"),
        500.. if c.http.write => say(Code::OutcomeUnknown, &format!("Jira failed during the write ({status})"), c.after()),
        500.. => Refusal { retry_after_seconds: out.retry_after(), ..say(Code::ServiceUnavailable, &format!("Jira failed on its side ({status})"), "try again later") },
        _ => say(Code::ServiceRefused, &with(&format!("Jira answered with the status {status}")), "look for this status in the documentation of the call"),
    })
}

/// Reads the error texts of an answer.
fn messages(out: &Response) -> Result<String, Mismatch> {
    let v = out.json()?;
    let mut all = v.read_strings("errorMessages")?;
    all.extend(v.read_texts("errors")?.into_iter().map(|(k, t)| format!("{k}: {t}")));
    let one = v.read_str("message")?;
    if !one.is_empty() {
        all.push(one);
    }
    Ok(all.join("; "))
}
