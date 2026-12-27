use crate::clean::{clean, line};
use crate::json::{self, record, some, some_list, some_number, Value};
use crate::text;
use std::fmt;

macro_rules! codes {
    ($($name:ident $text:literal $exit:literal $retry:ident $meaning:literal,)*) => {
        /// The cause of a refusal. The list is closed, and the values do not change. An error that only one service has does not get a code
        /// here: it is a `ServiceRefused` with its own code in [`Refusal::service_code`].
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        pub enum Code { $(#[doc = $meaning] $name,)* }

        /// Every code with its exit status and its meaning.
        pub const CODES: &[CodeInfo] = &[$(CodeInfo { code: Code::$name, name: $text, exit: $exit, retry: Retry::$retry, meaning: $meaning },)*];
    };
}

codes! {
    InvalidInput "invalid_input" 2 AfterChange "An argument is wrong. Nothing was changed.",
    TokenMissing "token_missing" 10 AfterChange "No token was given.",
    TokenExpired "token_expired" 11 AfterChange "The service says that the token expired.",
    TokenRejected "token_rejected" 12 AfterChange "The service does not accept the token: wrong, revoked, or no reason given.",
    MissingPermission "missing_permission" 13 AfterChange "The token or the account lacks a right. The refusal names it.",
    NoAccess "no_access" 14 AfterChange "The object exists, but this account cannot use it.",
    NotFound "not_found" 15 No "The service says that the object does not exist.",
    NotVisibleOrNotFound "not_visible_or_not_found" 16 AfterChange "The object does not exist or is hidden. The service does not say which.",
    RateLimited "rate_limited" 17 AfterWait "Too many calls. The refusal carries the wait when the service gives one.",
    Network "network" 18 AfterWait "The service was not reached, or a read got no answer. Nothing was changed.",
    ServiceUnavailable "service_unavailable" 19 AfterWait "The service failed on its side. Nothing was changed.",
    ServiceRefused "service_refused" 20 No "The service refused for a reason of its own. The refusal carries its code.",
    RuleViolation "rule_violation" 21 AfterChange "A rule of the local rules file forbids the write.",
    NotConfirmed "not_confirmed" 22 AfterChange "The confirmation said no, or nobody could answer.",
    TargetChanged "target_changed" 23 AfterChange "The target is not in the state that the plan shows.",
    AlreadyApplied "already_applied" 24 No "This plan ran before.",
    PlanUnusable "plan_unusable" 25 AfterChange "The plan is unknown, too old, damaged, or made for another account.",
    OutcomeUnknown "outcome_unknown" 26 CheckFirst "The write was sent, but no clear answer came, or only a part of it is done. It may have landed.",
    Conflict "conflict" 27 AfterChange "The service refused because of the present state: another change came at the same time, or the thing is there already.",
    TooLarge "too_large" 28 AfterChange "A limit of the service or of the tool is reached: the size of the input or the answer, or a number of entries.",
    Internal "internal" 1 No "The error is on this computer or in the program.",
}

/// Says if the same call makes sense again.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Retry {
    /// The same call gives the same answer.
    No,
    /// First do what `next` says.
    AfterChange,
    /// The same call can work later.
    AfterWait,
    /// Look at the target first, because the write may have landed.
    CheckFirst,
}

impl Retry {
    pub fn name(self) -> &'static str {
        match self {
            Retry::No => "no",
            Retry::AfterChange => "after_change",
            Retry::AfterWait => "after_wait",
            Retry::CheckFirst => "check_first",
        }
    }
}

/// One code with its exit status.
#[derive(Clone, Copy, Debug)]
pub struct CodeInfo {
    pub code: Code,
    pub name: &'static str,
    pub exit: i32,
    pub retry: Retry,
    pub meaning: &'static str,
}

impl Code {
    fn info(self) -> &'static CodeInfo {
        &CODES[self as usize]
    }

    pub fn name(self) -> &'static str {
        self.info().name
    }

    /// The exit status of a program that ends with this code.
    pub fn exit(self) -> i32 {
        self.info().exit
    }

    pub fn named(name: &str) -> Option<Code> {
        CODES.iter().find(|c| c.name == name).map(|c| c.code)
    }
}

impl fmt::Display for Code {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// An error that explains itself.
#[derive(Clone, Debug, PartialEq)]
pub struct Refusal {
    pub code: Code,
    pub service: String,
    /// The action, in words.
    pub tried: String,
    /// What stopped it.
    pub cause: String,
    /// What the caller can do.
    pub next: String,
    pub retry: Retry,
    /// The wait that the service gave. Zero means that it gave none.
    pub retry_after_seconds: i64,
    /// The scopes or permissions that the call needs and does not have.
    pub missing: Vec<String>,
    /// The scopes or permissions that the token has, when the service tells them.
    pub granted: Vec<String>,
    /// The error code of the service, unchanged.
    pub service_code: String,
    pub http_status: u16,
}

/// Makes a refusal with the usual retry advice of its code.
pub fn refuse(code: Code, tried: impl Into<String>, cause: impl Into<String>, next: impl Into<String>) -> Refusal {
    Refusal {
        code,
        service: String::new(),
        tried: tried.into(),
        cause: cause.into(),
        next: next.into(),
        retry: code.info().retry,
        retry_after_seconds: 0,
        missing: vec![],
        granted: vec![],
        service_code: String::new(),
        http_status: 0,
    }
}

impl Refusal {
    /// The same refusal with the name of the service.
    pub fn of(mut self, service: &str) -> Refusal {
        self.service = service.to_string();
        self
    }

    /// The same refusal with the names of the rights that are missing.
    pub fn missing(mut self, names: Vec<String>) -> Refusal {
        self.missing = names;
        self
    }

    pub fn to_json(&self) -> Value {
        record([
            ("code", Some(self.code.name().into())),
            ("service", some(&self.service)),
            ("tried", Some((&self.tried).into())),
            ("cause", Some((&self.cause).into())),
            ("next", Some((&self.next).into())),
            ("retry", Some(self.retry.name().into())),
            ("retry_after_seconds", some_number(self.retry_after_seconds)),
            ("missing", some_list(&self.missing)),
            ("granted", some_list(&self.granted)),
            ("service_code", some(&self.service_code)),
            ("http_status", some_number(self.http_status.into())),
        ])
    }

    /// The refusal for a person.
    pub fn text(&self) -> String {
        let mut out = format!("refused: {}\n", self.code);
        for (name, value) in [("tried", self.tried.clone()), ("cause", self.cause.clone()), ("missing", self.missing.join(", ")), ("next", self.next.clone()), ("retry", self.retry_text())] {
            if !value.is_empty() {
                out += &format!("  {:<8} {}\n", format!("{name}:"), clean(&value).replace('\n', "\n           "));
            }
        }
        out
    }

    fn retry_text(&self) -> String {
        match self.retry {
            Retry::AfterChange => "only after the step above; the same call fails again now".into(),
            Retry::AfterWait if self.retry_after_seconds > 0 => format!("yes, after {}", text::duration(self.retry_after_seconds.saturating_mul(text::SECOND))),
            Retry::AfterWait => "yes, later; the service gave no wait".into(),
            Retry::CheckFirst => "not before you looked at the target; the write may have landed".into(),
            Retry::No => "no, the same call gives the same answer".into(),
        }
    }
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "{}: {}: {}", self.code, line(&self.tried), line(&self.cause))
    }
}

/// What a call of docket can end with.
#[derive(Clone, Debug, PartialEq)]
pub enum Error {
    /// The caller can act on it.
    Refusal(Box<Refusal>),
    /// An error of this computer or of the program.
    Other(String),
}

pub type Result<T> = std::result::Result<T, Error>;

impl Error {
    pub fn other(text: impl Into<String>) -> Error {
        Error::Other(text.into())
    }

    pub fn refusal(&self) -> Option<&Refusal> {
        match self {
            Error::Refusal(r) => Some(r),
            Error::Other(_) => None,
        }
    }

    /// The code of a refusal.
    pub fn code(&self) -> Option<Code> {
        self.refusal().map(|r| r.code)
    }

    /// The service says that the object is not there, or it does not say if it is only hidden.
    pub fn is_absent(&self) -> bool {
        matches!(self.code(), Some(Code::NotFound | Code::NotVisibleOrNotFound))
    }

    /// Changes a refusal, and leaves every other error as it is.
    pub fn map(mut self, change: impl FnOnce(&mut Refusal)) -> Error {
        if let Error::Refusal(r) = &mut self {
            change(r);
        }
        self
    }

    /// Puts the name of the service into a refusal that has none.
    pub fn named(self, service: &str) -> Error {
        self.map(|r| {
            if r.service.is_empty() {
                r.service = service.to_string();
            }
        })
    }

    /// The cause alone.
    pub fn cause(&self) -> &str {
        match self {
            Error::Refusal(r) => &r.cause,
            Error::Other(s) => s,
        }
    }
}

impl From<Refusal> for Error {
    fn from(r: Refusal) -> Error {
        Error::Refusal(Box::new(r))
    }
}

impl From<json::Mismatch> for Error {
    fn from(e: json::Mismatch) -> Error {
        Error::Other(e.0)
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Error::Refusal(r) => r.fmt(f),
            Error::Other(s) => f.write_str(s),
        }
    }
}

impl std::error::Error for Error {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_code_has_its_exit_status() {
        for (n, c) in CODES.iter().enumerate() {
            assert_eq!(c.code as usize, n);
            assert_eq!(Code::named(c.name), Some(c.code));
            assert!(CODES[..n].iter().all(|x| x.exit != c.exit) && c.exit != 0);
        }
    }

    #[test]
    fn text_and_json() {
        let mut r = refuse(Code::RateLimited, "read\x1b", "a\nb", "wait").of("s");
        r.retry_after_seconds = 90;
        assert_eq!(r.text(), "refused: rate_limited\n  tried:   read\\x1b\n  cause:   a\n           b\n  next:    wait\n  retry:   yes, after 1m30s\n");
        assert_eq!(r.to_string(), "rate_limited: read\\x1b: a\\nb");
        assert_eq!(r.to_json().plain(), r#"{"code":"rate_limited","service":"s","tried":"read\u001b","cause":"a\nb","next":"wait","retry":"after_wait","retry_after_seconds":90}"#);
    }
}
