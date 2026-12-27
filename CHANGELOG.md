# Changelog

The form follows [Keep a Changelog](https://keepachangelog.com), and the versions follow semantic versioning. Before v1.0.0 a minor
version can change the API of the library, a command, a flag, an exit status, a JSON field or the form of the rules file, and this file names each
change. A patch version does not.

## 0.0.4 - 2026-12-27

- A `yes` that you typed before docket asked no longer confirms a plan. Before, a word that was still waiting in the terminal counted as the answer.
  The questions of `docket login` drop such an early answer too, also the one for the token.
- The service, the account and the target stand again right above the question, because a long plan pushes its first lines off the screen. Plans,
  their JSON and their hashes stay the same.
- The text of a failed connection never holds the address with its query.
- The link of a question in `docket dialog` must have https. The description of the messages for a host program no longer names the kinds `confirm`
  and `file`, which docket never sent.
- JSON with a key that is there twice, or with a number that is too large, keeps its meaning when docket writes it again.

## 0.0.3 - 2026-12-27

- A file whose name has a line break or another control character is refused as an attachment. In Jira such a name could change the form that
  carries the file.
- A token with a line break or another control character is refused before it goes into the keychain or into a request. On macOS a second line could
  have been a second command for the program of the keychain. `docket login` refused such a token before too.
- The invisible sign that turns a character into a picture is now shown as `\ufe0f` when it does not belong to an emoji, for example inside an
  address. Plans that were made before stay valid.

## 0.0.2 - 2026-12-27

- A fourth tracker: Linear, for reading and for every change. `--demo=linear` tries it without an account. The module was built from the public
  documentation of Linear and was not yet tried on a real workspace; its tests use an invented server. A project of docket is a team there.
  [The page](docs/trackers/linear.md) names the source of each call and what the documentation does not say.

## 0.0.1 - 2026-12-27

The first version.

- Three trackers: Jira Cloud, Vikunja and Kanboard.
- docket was first written in Go, and this version is in Rust. The Go program was tried on Vikunja 2.9.1 and Kanboard 1.2.60, for reading and
  for changes, and on a real Jira site for reading. The Rust program was tested only against the fake servers so far.
- Read an issue with its comments, search in the language of the tracker, and find a person by name. In Jira also the history of an issue.
- `docket login` saves a tracker, an address and an account as a profile, and the token in the keychain of macOS or Linux. `status`, `switch` and
  `logout` belong to it. Several profiles work side by side: `--profile`, `DOCKET_PROFILE`, or a file `.docket.yaml` in a folder. Variables work
  without a login, for example in CI.
- Create an issue, comment, change an own comment, set fields and labels, assign, move, link, and attach a file.
- `project list` and `project show`, and plans to create, change and delete a project. In Vikunja and Kanboard also plans to add and rename a status.
- Custom fields in Jira: `docket fields` proposes names for them, `field list` shows them, and plans create, attach, detach and delete them.
- Each write has a plan that shows the old and the new value. It needs a yes in the terminal, from a program of the settings file, or by a signed
  approval. It runs once, for one hour, and only if the issue is still the same. `plans` and `discard` manage the saved plans.
- After a write the issue is read again. A difference from the plan is named, and a write that is not there is `outcome_unknown`.
- Rules of a team in a YAML file for each profile: allowed moves, needed fields and labels, fixed fields, and deletions. A write to a project that the
  file does not name is refused. A program that uses the library can have rules of its own.
- `check` says whose token it is and what it may do, with the reason for each ability that is missing.
- `DOCKET_READ_ONLY`: no write leaves the program.
- A log of the commands and their calls, without a token or a text, and `docket log` to read it. `--trace` shows each request of one command.
- Each refusal has a code, a cause, a next step and an exit status of its own. `--json` works for every command.
- `docket describe` and `docket dialog`: another program can show the profiles and ask for a login in its own window.
- `--demo`, `--demo=vikunja` and `--demo=kanboard`: try every command without an account.
- `docket completion bash`, `zsh` or `fish`: a script that completes commands, flags and file names with the Tab key.
- `install.sh` installs the program on macOS and Linux and checks its checksum.
- A plugin for Claude Code and Codex with a skill for AI agents. It also leads through the setup.
- A Rust library. The core knows no service, and each tracker is a crate. `docket_core::testing` has the tests that a module must pass, and
  [docs/new-module.md](docs/new-module.md) shows how to write one.
