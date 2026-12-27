//! Keeps the token of each profile in the keychain of the system.

use docket_base::{command_token, refuse, Code, Ctx, Result, Secret, TokenSource};
use std::io::Write;
use std::process::{Command, Stdio};
use std::sync::Arc;

pub trait Keychain: Send + Sync {
    /// Stores the token and checks that it comes back unchanged.
    fn put(&self, ctx: &Ctx, profile: &str, token: &Secret) -> Result<()>;
    fn get(&self, profile: &str) -> TokenSource;
    fn remove(&self, profile: &str) -> Result<()>;
}

/// The name of the entries. A token that a person stored by hand for DOCKET_TOKEN_COMMAND has another one.
const SERVICE: &str = "docket-profile";
/// The name that the first versions used. A token there still works.
const OLD_SERVICE: &str = "docket-connection";

/// Uses the program of the system: `security` on macOS, and `secret-tool` for the Secret Service on Linux.
#[derive(Clone, Copy)]
pub struct System {
    mac: bool,
}

impl System {
    pub fn here() -> System {
        System { mac: cfg!(target_os = "macos") }
    }

    fn read(self, service: &str, name: &str, profile: &str) -> TokenSource {
        if self.mac {
            command_token("security", &["find-generic-password", "-s", service, "-a", profile, "-w"])
        } else {
            command_token("secret-tool", &["lookup", "service", service, name, profile])
        }
    }
}

/// Runs a program with this input. The result says if it succeeded, and what it wrote on the error output.
fn run(program: &str, args: &[&str], input: &str) -> (bool, String) {
    let child = Command::new(program).args(args).stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::piped()).spawn();
    let Ok(mut child) = child else { return (false, "it did not start".into()) };
    if let Some(mut to) = child.stdin.take() {
        let _ = to.write_all(input.as_bytes());
    }
    match child.wait_with_output() {
        Ok(out) => (out.status.success(), String::from_utf8_lossy(&out.stderr).into_owned()),
        Err(_) => (false, "it did not end".into()),
    }
}

impl Keychain for System {
    fn get(&self, profile: &str) -> TokenSource {
        let (new, old) = (self.read(SERVICE, "profile", profile), self.read(OLD_SERVICE, "connection", profile));
        Arc::new(move |ctx| new(ctx).or_else(|e| old(ctx).map_err(|_| e)))
    }

    fn put(&self, ctx: &Ctx, profile: &str, token: &Secret) -> Result<()> {
        // `security -i` takes each line as a command.
        if token.has_control() {
            let cause = "the token has a line break or another control character, so it is not one token";
            return Err(refuse(Code::InvalidInput, "store the token in the keychain", cause, "copy only the token, and log in again").into());
        }
        // The token goes through the standard input, because other users can see the arguments of a process.
        let (program, (stored, _)) = if self.mac {
            let quoted = token.reveal().replace('\\', r"\\").replace('"', r#"\""#);
            let line = format!("add-generic-password -U -s \"{SERVICE}\" -a \"{profile}\" -w \"{quoted}\"\n");
            ("security", run("security", &["-i"], &line))
        } else {
            let label = format!("--label=docket {profile}");
            ("secret-tool", run("secret-tool", &["store", &label, "service", SERVICE, "profile", profile], token.reveal()))
        };
        if stored && self.read(SERVICE, "profile", profile)(ctx).is_ok_and(|back| back == *token) {
            return Ok(());
        }
        let cause = format!("the program {program} did not store it; on Linux it needs a desktop with a keyring");
        let next = "give --token-command with a command that prints the token, for example of a password manager; docket does not write a token into a file";
        Err(refuse(Code::TokenMissing, "store the token in the keychain", cause, next).into())
    }

    fn remove(&self, profile: &str) -> Result<()> {
        for (service, name) in [(SERVICE, "profile"), (OLD_SERVICE, "connection")] {
            let (program, (done, said)) = if self.mac {
                ("security", run("security", &["delete-generic-password", "-s", service, "-a", profile], ""))
            } else {
                ("secret-tool", run("secret-tool", &["clear", "service", service, name, profile], ""))
            };
            // An entry that is not there is no failure: security says so, and secret-tool ends without a message.
            if !done && !said.contains("could not be found") && (self.mac || !said.trim().is_empty()) {
                let next = format!("remove the entry {service} for {profile} by hand, then do it again");
                return Err(refuse(Code::ServiceRefused, "remove the token from the keychain", format!("the program {program} failed"), next).into());
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::{folder, script};

    const SECURITY: &str = r#"#!/bin/sh
KEYS=$(dirname "$0")
echo "$@" >> "$KEYS/args"
case "$1" in
-i) cat > "$KEYS/in"; sed 's/.* -w "\(.*\)"$/\1/; s/\\\(.\)/\1/g' "$KEYS/in" > "$KEYS/token" ;;
find-generic-password) cat "$KEYS/token" ;;
delete-generic-password) [ -f "$KEYS/token" ] || { echo "The specified item could not be found in the keychain." >&2; exit 44; }; rm "$KEYS/token" ;;
esac
"#;
    const SECRET_TOOL: &str = r#"#!/bin/sh
KEYS=$(dirname "$0")
echo "$@" >> "$KEYS/args"
case "$1" in
store) cat > "$KEYS/token" ;;
lookup) cat "$KEYS/token" ;;
clear) rm -f "$KEYS/token" ;;
esac
"#;

    /// The programs are small scripts here, first in PATH. No other test uses the keychain of the system.
    #[test]
    fn the_keychain_of_the_system() {
        const TOKEN: &str = r#"a-"token"-with\signs"#;
        let (ctx, token) = (Ctx::background(), Secret::new(TOKEN));
        let dir = folder();
        script(&dir.join("security"), SECURITY);
        script(&dir.join("secret-tool"), SECRET_TOOL);
        std::env::set_var("PATH", format!("{}:/usr/bin:/bin", dir.display()));
        for mac in [true, false] {
            let k = System { mac };
            k.put(&ctx, "home", &token).unwrap();
            assert_eq!(k.get("home")(&ctx).unwrap().reveal(), TOKEN);
            for _ in 0..2 {
                k.remove("home").unwrap(); // the second time there is nothing left
            }
            assert!(k.get("home")(&ctx).is_err());
        }
        // A second line would be a second command for `security -i`.
        for bad in ["a-token\ndelete-keychain x", "a-token\r", "a-token\x1b[2K", "a-token\u{85}"] {
            for mac in [true, false] {
                let _ = std::fs::remove_file(dir.join("in"));
                let e = System { mac }.put(&ctx, "home", &Secret::new(bad)).unwrap_err();
                let r = e.refusal().unwrap();
                assert!(r.code == Code::InvalidInput && r.cause.contains("a line break or another control character") && !r.text().contains("a-token"), "{e}");
                assert!(!dir.join("in").exists() && !dir.join("token").exists(), "the token went to a program");
            }
        }
        let args = std::fs::read_to_string(dir.join("args")).unwrap();
        assert!(args.contains("-i") && args.contains("store") && !args.contains("signs"), "the token is an argument: {args}");
        // Without a keychain nothing is stored, and the refusal names the other way.
        script(&dir.join("secret-tool"), "#!/bin/sh\nexit 1\n");
        let e = System { mac: false }.put(&ctx, "home", &token).unwrap_err();
        let r = e.refusal().unwrap();
        assert!(r.next.contains("--token-command") && !r.text().contains(TOKEN), "{e}");
    }
}
