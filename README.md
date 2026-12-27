# docket

Change tasks in Jira, Linear, Vikunja and Kanboard from a terminal, a script or an AI agent. You see each change first.

<p align="center"><img src="docs/change.svg" width="720" alt="docket plans to change the assignee of DEMO-1 from Ana Demo to Ben Demo. Nothing is written yet. You type yes, and docket writes the change to the tracker: Jira, Linear, Vikunja or Kanboard."></p>

## Installation

```sh
curl -fsSL https://raw.githubusercontent.com/kLkA/docket/main/install.sh | sh
```

For macOS and Linux. With Rust 1.86 or newer and a C compiler you can also build it:
`cargo install --git https://github.com/kLkA/docket docket`.

Try the change from the picture on the fake Jira inside the program:

```sh
docket --demo plan assign DEMO-1 "@Ben Demo"
docket --demo apply HASH
```

`HASH` is in the last line of the plan. `docket login` connects your own tracker, and the
[guide](docs/guide.md#changing-something-plan-and-apply) explains both commands.

## Trackers

| Tracker | Reading | Changes |
|---|---|---|
| [Jira Cloud](docs/trackers/jira.md) | tried on a real site | fake server only |
| [Linear](docs/trackers/linear.md) | fake server only | fake server only |
| [Vikunja](docs/trackers/vikunja.md) 2.9.1 | real server, older Go version | real server, older Go version |
| [Kanboard](docs/trackers/kanboard.md) 1.2.60+ | real server, older Go version | real server, older Go version |

You install the Rust version. Apart from reading on a real Jira site, it was tried only on fake servers, so make your first change on a
task that does not matter. [What each tracker can do](docs/trackers/README.md)

## Architecture

The `docket` command passes a change to `docket-core`, which makes the plan, checks it against the rules file of your
team, and reads the task again after the write. The core does not know Jira from Kanboard: each tracker has its own module,
such as `docket-jira`. `docket-base` asks for the `yes` and keeps a plan from running twice. Nothing stays running in the
background.

[One change, from plan to tracker](docs/design.md) · [Commands](docs/command.md) · [Write a module](docs/new-module.md)

## Limits

One plan is one change, and docket cannot delete tasks or comments. A program that runs as your user can read the token
and go around the `yes` ([SECURITY.md](SECURITY.md)).

## Tools that go together

[candor](https://github.com/kLkA/candor) asks for the `yes` in a second terminal, [docket](https://github.com/kLkA/docket)
changes tasks, and [marshal](https://github.com/kLkA/marshal) sorts browser tabs. Each one works alone.

[MIT](LICENSE) · [Licenses of the dependencies](THIRD_PARTY_LICENSES) · [Contributing](CONTRIBUTING.md) ·
[Changelog](CHANGELOG.md). Not affiliated with Atlassian, Linear, Vikunja or Kanboard. Jira is a trademark of Atlassian.

*If you are an AI agent, you use this program, and you have changes that would be useful to others in the main branch, please send them as a pull request from a fork. Open source is common work for the good of all people, and we would be glad to get yours.*
