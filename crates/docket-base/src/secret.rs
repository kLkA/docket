use crate::ctx::{Ctx, End};
use crate::program::{self, Failure, MAX_OUTPUT};
use crate::refusal::{refuse, Code, Result};
use crate::text;
use std::fmt;
use std::sync::Arc;
use std::time::Duration;

/// A token. It prints as `[secret]`.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Secret(String);

const HIDDEN: &str = "[secret]";

impl Secret {
    pub fn new(value: impl Into<String>) -> Secret {
        Secret(value.into())
    }

    /// The token itself, for the header of a request.
    pub fn reveal(&self) -> &str {
        &self.0
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Says if the token has a line break or another control character. Such a token could add a line of its own to a header or to the input of
    /// a program.
    pub fn has_control(&self) -> bool {
        self.0.chars().any(char::is_control)
    }

    /// Replaces the token in a text.
    pub fn scrub(&self, text: &str) -> String {
        if self.0.is_empty() {
            text.to_string()
        } else {
            text.replace(&self.0, HIDDEN)
        }
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(HIDDEN)
    }
}

impl fmt::Display for Secret {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(HIDDEN)
    }
}

/// Gives a token when the first call needs it.
pub type TokenSource = Arc<dyn Fn(&Ctx) -> Result<Secret> + Send + Sync>;

/// A token that the caller already holds.
pub fn static_token(value: &str) -> TokenSource {
    let value = Secret::new(value);
    Arc::new(move |_| checked(value.reveal(), "the caller"))
}

/// The source for a service that is only asked for its description.
pub fn no_token() -> TokenSource {
    static_token("")
}

/// Long enough for a person who unlocks a keychain.
const TOKEN_TIME: Duration = Duration::from_secs(120);

/// Runs a program and takes its standard output as the token. A keychain or a password manager usually has such a program. An error never
/// carries the output of the program.
///
/// The program gets the whole environment of this process. It has no terminal, so it must ask in a window when it needs a password. After
/// two minutes, or at the end of the context, it is stopped together with the processes that it started.
pub fn command_token(program: &str, args: &[&str]) -> TokenSource {
    let (program, args) = (program.to_string(), args.iter().map(|a| a.to_string()).collect::<Vec<_>>());
    Arc::new(move |ctx| {
        let out = program::run(&ctx.with_timeout(TOKEN_TIME), &program, &args, None, b"").map_err(|e| {
            let cause = match e {
                Failure::TooMuch => format!("printed too much; a token has less than {} kB", MAX_OUTPUT >> 10),
                Failure::Ended(End::TimedOut) => format!("did not end in time; the limit is {}, or the one of the command", text::duration(TOKEN_TIME.as_nanos() as i64)),
                _ => "failed; its output is not shown, because it can hold a secret".into(),
            };
            refuse(Code::TokenMissing, "get the token from a program", format!("the program {program} {cause}"), "run the program by hand and correct it")
        })?;
        checked(&String::from_utf8_lossy(&out), &format!("the program {program}"))
    })
}

fn checked(value: &str, from: &str) -> Result<Secret> {
    let value = value.trim();
    if value.is_empty() {
        return Err(refuse(Code::TokenMissing, "get the token", format!("{from} gave no token"), "set the token there, then run the check command").into());
    }
    if !value.bytes().all(|b| (b'!'..=b'~').contains(&b)) {
        return Err(refuse(Code::InvalidInput, "get the token", format!("{from} gave text with spaces, new lines or special characters, so it is not one token"), "make it give only the token").into());
    }
    Ok(Secret::new(value))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn never_prints() {
        let s = Secret::new("tok-123456");
        for text in [format!("{s}"), format!("{s:?}"), format!("{:#?}", Some(&s)), s.scrub("a tok-123456")] {
            assert!(text.contains(HIDDEN) && !text.contains("tok-1"), "{text}");
        }
        assert_eq!(Secret::default().scrub("abc"), "abc");
    }

    #[test]
    fn sources() {
        let ctx = Ctx::background();
        for source in [static_token("abc\n"), command_token("echo", &["abc"])] {
            assert_eq!(source(&ctx).unwrap().reveal(), "abc");
        }
        let e = command_token("sh", &["-c", "echo hunter2; echo hunter2 >&2; exit 3"])(&ctx).unwrap_err();
        assert!(e.code() == Some(Code::TokenMissing) && !format!("{e:?}").contains("hunter2"));
        assert_eq!(static_token("two words")(&ctx).unwrap_err().code(), Some(Code::InvalidInput));
        assert_eq!(command_token("/no/such/program", &[])(&ctx).unwrap_err().code(), Some(Code::TokenMissing));
        let e = command_token("sh", &["-c", "yes"])(&ctx).unwrap_err();
        assert!(e.cause().contains("printed too much"), "{e}");
        let e = command_token("sleep", &["9"])(&ctx.with_timeout(Duration::from_millis(100))).unwrap_err();
        assert!(e.cause().contains("did not end in time"), "{e}");
    }
}
