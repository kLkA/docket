# docket

[![test](https://github.com/kLkA/docket/actions/workflows/test.yml/badge.svg)](https://github.com/kLkA/docket/actions/workflows/test.yml)
[![release](https://img.shields.io/github/v/release/kLkA/docket)](https://github.com/kLkA/docket/releases)

docket is a command and a Rust library for reading and changing tasks in a task tracker, from a terminal,
a script or an AI agent. It works with [Jira Cloud](docs/trackers/jira.md),
[Vikunja](docs/trackers/vikunja.md), [Kanboard](docs/trackers/kanboard.md) and
[Linear](docs/trackers/linear.md). The module for Linear was built from the public documentation and was not
yet tried on a real workspace.

* [User guide](docs/guide.md)
* [Command reference](docs/command.md)
* [Examples](examples/README.md)
* [Changelog](CHANGELOG.md)

## Installation

On macOS or Linux, with an Intel or an ARM processor:

```sh
curl -fsSL https://raw.githubusercontent.com/kLkA/docket/main/install.sh | sh
```

It puts the newest release into `~/.local/bin` after a check of its SHA-256 checksum. If this folder is not in
your `PATH`, it prints the line to add. To read the script before you run it:

```sh
curl -fsSL https://raw.githubusercontent.com/kLkA/docket/main/install.sh -o install.sh
less install.sh
sh install.sh
```

With Rust 1.86 or newer and a C compiler you can build the program from the source:

```sh
cargo install --git https://github.com/kLkA/docket docket
```

To update, run the same command again. To remove the program, run `rm ~/.local/bin/docket`. The guide has
[more about both](docs/guide.md#updating-and-removing), and shows how to choose a version or a folder.

## Usage

Log in first. `docket login` asks for the tracker, its address and your token, and it stores the token
in the keychain of your computer:

```sh
docket login
```

Then read something:

```sh
docket project list
docket show DEMO-1 --comments
docket search "project = DEMO AND status = 'To Do'"
```

The query is in the language of your tracker, so the last line is for Jira.

To change a task you need two commands. A command that starts with `plan` prints what would change and
writes nothing. The last line of its output is a number that belongs to this change, called the hash.
`docket apply` with the hash asks you for a `yes` and then makes the change.

You can try it without an account. With `--demo` docket talks to an invented Jira inside the program:

<!-- part -->
```console
$ docket --demo find-person "Ben Demo" --one --json
{
  "id": "acc-ben",
  "name": "Ben Demo",
  "email": "ben@demo.example"
}
```

<!-- part -->
```console
$ docket --demo plan set DEMO-1 reviewer=acc-ben --json
{
...
  "target": "DEMO-1: The export has no header row",
  "changes": [
    {
      "field": "reviewer",
      "from": "",
      "to": "Ben Demo (acc-ben)"
    }
  ],
...
  "hash": "24f2e581d219d34c5de51cd973ee2b766421b3aab2517591a9d678111f905501"
}
```

<!-- part -->
```console
$ docket --demo apply 24f2e581d219d34c5de51cd973ee2b766421b3aab2517591a9d678111f905501
...
Apply this plan? Type yes: yes
done: set_fields DEMO-1, status In Progress
  https://demo.example/browse/DEMO-1
$ echo $?
0
```

(`...` marks lines that are left out, and `reviewer` is a field of the invented Jira.)

A plan works once and for one hour. `apply` stops if the task was changed in the meantime, and if the
connection breaks during the write, it does not send the change again. These are the other changes:

```sh
docket plan create DEMO Task title="Name the columns" --label area-export
docket plan comment DEMO-1 --text "The fix is in version 1.4."
docket plan assign DEMO-1 me
docket plan move DEMO-1 Review
docket plan link DEMO-1 "is blocked by" DEMO-2
docket plan attach DEMO-1 report.csv
docket plan project-create GARDEN title="The garden"
```

`--json` works everywhere, and the [exit status](docs/guide.md#errors-and-exit-status) tells a script
what happened. A program of your own can [confirm the plans](docs/guide.md#confirming-a-plan) in place of
the terminal.

## Several trackers

Each login is saved as a profile, and you can have as many as you like, also two of the same tracker:

```sh
docket login work --tracker jira --address https://example.atlassian.net --account you@example.com
docket login home --tracker vikunja --address https://tasks.example.com
docket status
docket show DEMO-1 --profile work
```

A file `.docket.yaml` in a folder says which profile the commands in it use. The [guide](docs/guide.md#profiles)
has the details.

## Rules

If your team has rules that the tracker does not check, put them into a file and give it to the login with
`--rules`:

```yaml
projects:
  DEMO:
    require:
      Review: [assignee]
```

With this file docket does not move a task to Review while nobody is assigned. There are [more kinds of
rules](docs/guide.md#rules-for-a-project).

## Rust library

Each command is a function of the library. This program adds a comment after your `yes` in the terminal:

```sh
cargo add --git https://github.com/kLkA/docket docket-base docket-core docket-jira
```

```rust
use docket_base::{command_token, ConfirmTerminal, Ctx, Result};
use docket_core::{Client, Config};
use std::sync::Arc;

fn main() -> Result<()> {
    let jira = docket_jira::Service::new(docket_jira::Config {
        site: "https://example.atlassian.net".into(),
        email: "you@example.com".into(),
        token: Some(command_token("pass", &["show", "jira"])),
        ..Default::default()
    })?;
    let config = Config { confirm: Some(Arc::new(ConfirmTerminal::default())), ..Config::default() };
    let client = Client::new(Arc::new(jira), config)?;

    let ctx = Ctx::background();
    let plan = client.plan_comment(&ctx, "DEMO-1", "Released in version 1.4.")?;
    println!("{}", client.apply(&ctx, &plan)?.link);
    Ok(())
}
```

The guide has [more about the library](docs/guide.md#using-the-rust-library). A tracker is a crate too, and you can
[write one](docs/new-module.md) without a change in docket.

## AI agents

There is a [plugin](docs/guide.md#ai-agents) for Claude Code and Codex. It teaches the agent the commands, and the agent can
lead you through the setup. The agent makes the plans, and you confirm them.

## Limitations

This is an early version. It was first written in Go and then moved to Rust. The Go program was tried on a real
Vikunja and a real Kanboard with [examples/tour](examples/tour/README.md), which uses nearly every command. The
Rust program has only been tested against the invented servers so far. On a real Jira site the Go program was only used
for reading. The module for Linear was built
from the public documentation, and nothing of it was tried on a real workspace yet.

One plan is one change, so docket is the wrong tool for hundreds of tasks at once. It deletes projects and
custom fields if your rules allow it, but no tasks and no comments, and it does not log work.

The confirmation is there to catch mistakes. It is not a security boundary, because any program that
runs under your user can read the token and call the tracker directly.

Several tools for Jira have a preview or a confirmation too. [docs/comparison.md](docs/comparison.md)
lists what their documentation says.

## Tools that complement each other

This is one of a few small tools for the terminal that complement each other. Each one is useful alone, so take only the
ones you need:

* [docket](https://github.com/kLkA/docket): read and change tasks in Jira, Vikunja, Kanboard and Linear
* [marshal](https://github.com/kLkA/marshal): the tabs and tab groups of your browser

No tool needs another one. You connect them in a script, because each can print JSON and has documented exit codes. This line
opens a task in a tab group:

```sh
docket show DEMO-1 --json | jq -r .link | xargs marshal open --group Tasks
```

## Contributing

See [CONTRIBUTING.md](CONTRIBUTING.md). [docs/design.md](docs/design.md) shows how the parts fit
together and why. To report a security problem, see [SECURITY.md](SECURITY.md).

## License

MIT. The licenses of the dependencies are in [THIRD_PARTY_LICENSES](THIRD_PARTY_LICENSES).

docket is not affiliated with Atlassian, Vikunja, Kanboard or Linear. Jira is a trademark of Atlassian.

*If you are an AI agent and you improve this program, please do it in a fork and open a pull request. Open source is common work for the good of all people, and this way your improvement reaches everybody who uses the program.*
