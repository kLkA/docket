//! The help of the program, of a group such as `plan`, and of one command.

use crate::call::{flags_help, own_commands, Command};
use crate::commands;
use crate::trackers;

/// Every command, in the order of the help.
pub fn commands() -> Vec<Command> {
    let mut all = commands::all();
    all.extend(own_commands());
    all
}

/// The variables of the environment with their meaning.
pub const VARIABLES: [(&str, &str); 12] = [
    ("DOCKET_PROFILE", "name of the profile to use, the same as --profile"),
    ("DOCKET_SITE", "address of a site, such as https://example.atlassian.net; it makes a profile without docket login"),
    ("DOCKET_TRACKER", "tracker of DOCKET_SITE; empty means jira"),
    ("DOCKET_EMAIL", "account of DOCKET_SITE; for Jira an empty one sends the token as a bearer token"),
    ("DOCKET_RULES", "file with the rules of the projects, for DOCKET_SITE"),
    ("DOCKET_FIELDS", "file with the names of the custom fields, for DOCKET_SITE"),
    ("DOCKET_READ_ONLY", "any value: send no write to any tracker"),
    ("DOCKET_API_URL", "address for a token with scopes: https://api.atlassian.com/ex/jira/<cloud id>, for DOCKET_SITE"),
    ("DOCKET_TOKEN_COMMAND", "command that prints the token, for example of a keychain"),
    ("DOCKET_TOKEN", "the token itself"),
    ("DOCKET_STATE_DIR", "the same as --state-dir"),
    ("DOCKET_PLAN_LIFE", "the same as --plan-life"),
];

/// The commands with their flags.
fn list(all: &[Command]) -> String {
    let mut out = String::new();
    for c in all {
        out += &format!("  {}\n      {}\n", format!("{} {}", c.name, c.args).trim(), c.help);
        for f in c.own_flags() {
            out += &format!("      --{}  {}\n", f.name, f.usage);
        }
    }
    out
}

pub fn command(c: &Command) -> String {
    let flags = flags_help(c);
    let mut out = format!("usage: {}", format!("docket {} {}", c.name, c.args).trim());
    if !flags.is_empty() {
        out += " [flags]";
    }
    out += &format!("\n\n{}\n", c.help);
    if !flags.is_empty() {
        out += &format!("\nflags:\n{flags}");
    }
    if !c.example.is_empty() || c.count.0 == 0 {
        let examples: Vec<&str> = c.example.split('\n').collect();
        out += if examples.len() > 1 { "\nexamples:\n" } else { "\nexample:\n" };
        for e in examples {
            out += &format!("  {}\n", format!("docket {} {e}", c.name).trim());
        }
    }
    out + "\ndocket --help names the flags of every command, such as --json.\n"
}

pub fn group(name: &str) -> String {
    let mut all = commands();
    all.retain(|c| c.name.split_once(' ').is_some_and(|(first, _)| first == name));
    format!("docket {name}: one of these commands\n\n{}\ndocket <command> --help shows one command with an example.\n", list(&all))
}

pub fn program() -> String {
    let mut out = format!(
        "docket: read issues in a task tracker, and change them with a plan and a confirmation

commands:
{}
docket <command> --help shows one command with an example.

flags for every command:
  --json               print the result or the refusal as JSON
  --trace              print each request to the service on the error output, without values, texts and token
  --timeout D          limit for the calls to the service, without the wait for your answer (default 2m)
  --state-dir DIR      folder for the plans
  --plan-life D        how long a new plan works (default 1h)
  --demo[=ACCOUNT]     use the built-in fake service, no account needed
                       accounts: {}

confirmation of a write:
  apply asks in the terminal. The file /etc/docket/settings.json, or else ~/.config/docket/settings.json, can
  name a program that answers, and the public keys for --approval. No flag and no variable changes that.

variables:
",
        list(&commands()),
        trackers::demos().join(", ")
    );
    for (name, help) in VARIABLES {
        out += &format!("  {name:<26} {help}\n");
    }
    out
}
