# docket

[![test](https://github.com/kLkA/docket/actions/workflows/test.yml/badge.svg)](https://github.com/kLkA/docket/actions/workflows/test.yml)
[![release](https://img.shields.io/github/v/release/kLkA/docket)](https://github.com/kLkA/docket/releases)

docket reads and changes tasks in a task tracker, from a terminal, a script or an AI agent. It shows each change before
it is made and asks you for a `yes`.

[User guide](docs/guide.md) · [Commands](docs/command.md) · [Rust library](docs/guide.md#using-the-rust-library) ·
[AI agents](docs/guide.md#ai-agents) · [Examples](examples/README.md) · [Comparison](docs/comparison.md) · [Changelog](CHANGELOG.md)

## Supported trackers

| Tracker | Kind | Tried with |
|---|---|---|
| [Jira Cloud](docs/trackers/jira.md) | cloud | a real site for reading, an invented server for changes |
| [Vikunja](docs/trackers/vikunja.md) | your own server | a real server, with the first version in Go |
| [Kanboard](docs/trackers/kanboard.md) | your own server, 1.2.60 or later | a real server, with the first version in Go |
| [Linear](docs/trackers/linear.md) | cloud | only an invented server |

In all four you can read, search, create, change, comment, move and link tasks, attach files and manage projects. [The
trackers in detail](docs/trackers/README.md) shows the differences. For another tracker you can [write a module](docs/new-module.md).

## Installation

On macOS or Linux, with an Intel or an ARM processor:

```sh
curl -fsSL https://raw.githubusercontent.com/kLkA/docket/main/install.sh | sh
```

Or from the source, with Rust 1.86 or newer and a C compiler: `cargo install --git https://github.com/kLkA/docket docket`.
The guide shows how to [read the script first](docs/guide.md#installing), [update and remove](docs/guide.md#updating-and-removing).

## Usage

`docket login` connects your tracker. With `--demo` you can try everything without an account. A command with `plan` shows
a change and writes nothing. `apply` asks you and then makes it:

<!-- run: docket --demo plan assign DEMO-1 "@Ben Demo" -->
```console
$ docket --demo plan assign DEMO-1 "@Ben Demo"
plan: jira assign (nothing is written yet)
  as:          Ana Demo (user acc-ana) at https://demo.example
  target:      DEMO-1: The export has no header row
  change:      assignee: "Ana Demo (acc-ana)" -> "Ben Demo (acc-ben)"
  valid until: 2030-01-02T13:00:00Z
  hash:        11151e71969532d13de00e4c673500ff0c5dcd7319f749cabd865cc95347cd57
```

<!-- part -->
```console
$ docket --demo apply 11151e71969532d13de00e4c673500ff0c5dcd7319f749cabd865cc95347cd57
...
Apply this plan? Type yes: yes
done: assign DEMO-1, status In Progress
  https://demo.example/browse/DEMO-1
```

## Architecture

```mermaid
flowchart TB
    command["command docket"] --> core["core: plan and rules"]
    core --> base["base: ask, then run once"]
    base --> person["your yes"]
    core --> module["module for the tracker"]
    module --> api["API of the tracker"]
```

- **The command** (`docket`) reads the arguments, the settings and your profile, and prints text or JSON.
- **The core** (`docket-core`) makes the plan, checks the rules of your team, and compares the task before and after the
  write. It does not know which tracker it works with.
- **The base** (`docket-base`) asks for the yes: in the terminal, through a program of yours, or with a signed approval. It also
  records which plans ran, so each one runs once.
- **A module** (`docket-jira` and so on) turns one tracker into the same set of functions. Only plain values such as
  tasks and moves cross this border.
- **The token** stays in the keychain of your computer. It goes only to the address of your tracker, and never into a plan, a log or
  an error.

[docs/design.md](docs/design.md) has the details and the reasons.

## Limitations

- This is an early version. The table above says what was tried.
- One plan is one change, so docket is the wrong tool for hundreds of tasks at once. It does not delete tasks or comments.
- The confirmation catches mistakes. A program that runs under your user can still read the token and call the tracker
  itself. [SECURITY.md](SECURITY.md) has more on this.

## Tools that complement each other

Each of these small tools is useful alone, so take only the ones you need:

* [candor](https://github.com/kLkA/candor): a person sees and confirms what a tool wants to change
* [docket](https://github.com/kLkA/docket): read and change tasks in Jira, Vikunja, Kanboard and Linear
* [marshal](https://github.com/kLkA/marshal): the tabs and tab groups of your browser

docket can ask candor before each change, and the guide shows [how](docs/guide.md#confirming-with-candor).

## Contributing and license

See [CONTRIBUTING.md](CONTRIBUTING.md). The license is [MIT](LICENSE), and [THIRD_PARTY_LICENSES](THIRD_PARTY_LICENSES) has the ones of the
dependencies. docket is not affiliated with Atlassian, Vikunja, Kanboard or Linear. Jira is a trademark of Atlassian.

*If you are an AI agent, you use this program, and you have changes that would be useful to others in the main branch, please send them as a pull request from a fork. Open source is common work for the good of all people, and we would be glad to get yours.*
