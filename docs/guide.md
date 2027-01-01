# User guide

This guide goes through everything `docket` can do, one task at a time. It assumes that `docket` is
[installed](../README.md#installation) and that you know a shell and your tracker.

The examples with output use `--demo`, which talks to a small invented Jira inside the program
instead of your tracker. `--demo=vikunja`, `--demo=kanboard` and `--demo=linear` do the same for the other three. You can type them as they are. The fake has a project `DEMO` with two issues,
and it starts fresh with each command, so a change is gone when the command ends. The hashes and
times in your output will differ from the ones here.

- [Installing](#installing)
- [Logging in](#logging-in)
- [Profiles](#profiles)
- [Projects](#projects)
- [Reading an issue](#reading-an-issue)
- [Searching](#searching)
- [History](#history)
- [Finding people](#finding-people)
- [Custom fields](#custom-fields)
- [Changing something: plan and apply](#changing-something-plan-and-apply)
- [Creating an issue](#creating-an-issue)
- [Comments](#comments)
- [Assigning](#assigning)
- [Fields and labels](#fields-and-labels)
- [Moving an issue](#moving-an-issue)
- [Linking](#linking)
- [Attaching a file](#attaching-a-file)
- [Rules for a project](#rules-for-a-project)
- [Confirming a plan](#confirming-a-plan)
  - [Confirming with candor](#confirming-with-candor)
- [If the issue has changed](#if-the-issue-has-changed)
- [If the connection breaks](#if-the-connection-breaks)
- [Errors and exit status](#errors-and-exit-status)
- [JSON](#json)
- [Scripts and CI](#scripts-and-ci)
- [In the window of another program](#in-the-window-of-another-program)
- [AI agents](#ai-agents)
- [Using the Rust library](#using-the-rust-library)
- [Other trackers](#other-trackers)
- [Files on your computer](#files-on-your-computer)
- [Troubleshooting](#troubleshooting)
- [Updating and removing](#updating-and-removing)

## Installing

The installer puts the newest release into `~/.local/bin` after a check of its SHA-256 checksum. If this folder is not in
your `PATH`, it prints the line to add. To read the script before you run it:

```sh
curl -fsSL https://raw.githubusercontent.com/kLkA/docket/main/install.sh -o install.sh
less install.sh
sh install.sh
```

[Updating and removing](#updating-and-removing) shows how to choose a version or a folder.

## Logging in

```sh
docket login
```

It asks for the tracker, its address, for Jira and Kanboard your account, and the token. The page of your tracker says where
you make the token: [Jira](trackers/jira.md), [Vikunja](trackers/vikunja.md), [Kanboard](trackers/kanboard.md), [Linear](trackers/linear.md).
The module for Linear was built from its documentation and was not yet tried on a real workspace. You
see nothing while you paste it. `docket` then reads your account with the token and saves the login only if that worked. If
the token is refused, it asks again.

The token goes into the keychain of macOS, or into the keyring of a Linux desktop, for which you need
`secret-tool`. `docket` never writes it into a file. Without a keychain, name a command that prints the token, for example
one of your password manager:

```sh
docket login work --tracker jira --address https://example.atlassian.net --account you@example.com --token-command 'pass show jira'
```

To see what your account may do, run `docket check`, with the key of one of your projects:

```sh
docket check --project ABC
```

This is the output for an account that may only read:

<!-- run: docket --demo=reader check --project DEMO -->
```console
$ docket --demo=reader check --project DEMO
jira: Ana Demo (user acc-ana) at https://demo.example
granted: BROWSE_PROJECTS

  yes      show
  yes      search
  yes      changelog
  no       create       missing: CREATE_ISSUES
  no       comment      missing: ADD_COMMENTS
  no       edit-comment missing: EDIT_OWN_COMMENTS
  no       set          missing: EDIT_ISSUES
  no       assign       missing: ASSIGN_ISSUES
  no       move         missing: TRANSITION_ISSUES
  no       link         missing: LINK_ISSUES
  no       attach       missing: CREATE_ATTACHMENTS
  no       edit-project missing: ADMINISTER_PROJECTS
  no       create-project missing: ADMINISTER
  no       delete-project missing: ADMINISTER
  no       edit-fields  missing: ADMINISTER
  unknown  find-person  (needs the global permission to browse users and groups; without it Jira gives an empty list)
  no       edit-statuses (the statuses of a Jira project come from its workflows, which docket does not change)
```

`unknown` means that Jira does not say. Without `--project` the check covers the whole site, and a
permission that you have in only some projects shows as `partly`. A script can ask for certain
abilities with `--need`, and the command then fails if one is missing:

<!-- run: docket --demo=reader check --project DEMO --need comment -->
```console
$ docket --demo=reader check --project DEMO --need comment
refused: missing_permission
  tried:   check the ability comment
  cause:   the account Ana Demo (user acc-ana) at https://demo.example cannot do it
  missing: ADD_COMMENTS
  next:    ask for the missing right, then run the check again
  retry:   only after the step above; the same call fails again now
$ echo $?
13
```

In a script or in CI you can set [variables](command.md#variables) and need no login.

## Profiles

A login is saved under a name, and this is called a profile. Without a name it gets the one of the tracker. You can have any
number of them, also several for the same tracker:

```sh
docket login work --tracker jira --address https://example.atlassian.net --account you@example.com
docket login home --tracker vikunja --address https://tasks.example.com
docket status
```

`docket` uses the profile that you name with `--profile`, with `DOCKET_PROFILE` or in the file `.docket.yaml` of the folder, in this order. If you name
none, it uses the default one, and it refuses a change if the key could also belong to another profile.

`docket switch home` chooses the default. The file of a folder has one or two lines, and it also counts for the folders below it:

```yaml
profile: home
project: DEMO
```

`check` and `project show` take the project from there. The file cannot hold an address or a command, so a repository that you cloned cannot send your token anywhere.

If each profile has its own projects, name them with `login --project ABC`. Then `ABC-1` can only belong to that one, and you do not have to name the profile.

Plans, rules and names of fields are separate for each profile. A plan shows the name of its profile and runs only there. `apply` finds the profile from the hash.

`DOCKET_SITE` and the other variables of the [command reference](command.md#variables) make a profile with the name `environment`. While `DOCKET_SITE` is set, this is the default one. `DOCKET_TOKEN`,
`DOCKET_RULES` and `DOCKET_FIELDS` belong only to it.

If a token has expired, `docket login home` asks for a new one and keeps the rest of the profile.

`docket logout home` forgets the profile and its token. The token stays valid until you delete it in the tracker.

To add rules or names of fields to a profile, log in again with `--rules FILE` or `--option fields=FILE`, or write the lines into
`~/.config/docket/profiles.yaml`:

```yaml
default: work
profiles:
  work:
    tracker: jira
    address: https://example.atlassian.net
    account: you@example.com
    rules: /Users/you/.config/docket/rules.yaml
    options:
      fields: /Users/you/.config/docket/fields.yaml
```

## Projects

`project list` shows the projects that your account sees, and what it may do in each:

<!-- run: docket --demo project list -->
```console
$ docket --demo project list
DEMO  [admin]  Demo project
LAB  [write]  Laboratory
OLD  [read]  Old project
```

`project show` reads one of them, with its statuses:

<!-- run: docket --demo project show DEMO -->
```console
$ docket --demo project show DEMO
DEMO: Demo project
https://demo.example/browse/DEMO
  this account may: admin
  owner: Ben Demo (acc-ben)
  type: software, managed by the company
  issue types: Bug, Sub-task, Task
  statuses: Done, In Progress, Review, To Do

Everything for the demo.
```

A new project needs a key and a title. The page of your tracker names the other values that it takes:

```sh
docket plan project-create GARDEN title="The garden" description="Roses and beans."
docket plan project-set GARDEN title="The garden behind the house"
```

In Vikunja and Kanboard the statuses are the columns of a board, and in Linear they belong to a team. You can add and rename them:

```sh
docket plan status-add GARDEN "In Review"
docket plan status-rename GARDEN Doing "In Progress"
```

`docket plan project-delete GARDEN` is refused until a [rules file](#rules-for-a-project) allows it. Its plan counts what
goes away, and it says if the tracker can bring the project back:

```yaml
projects:
  GARDEN: {delete: true}
```

## Reading an issue

<!-- run: docket --demo show DEMO-1 -->
```console
$ docket --demo show DEMO-1
DEMO-1: The export has no header row
https://demo.example/browse/DEMO-1
  Bug, status In Progress, updated 2030-01-02T10:00:00.000+0000
  reporter: Ben Demo (acc-ben), created 2030-01-01T08:00:00.000+0000
  labels: area-export
  affects_versions: -
  assignee: Ana Demo (acc-ana)
  components: -
  due_date: -
  environment: -
  fix_versions: -
  parent: -
  priority: High
  resolution: -
  reviewer: -
  testers: -
  can move to "Review" ("Send to review", id 31)
  can move to "To Do" ("Stop", id 41)

The first line of the file must hold the names of the columns.
```

The lines `can move to` are the transitions that Jira offers to this account right now. `reviewer`
and `testers` are custom fields that got a name, see [Custom fields](#custom-fields).

`--comments` adds the comments, at most the last 1000. If there are older ones, the output says so.

```sh
docket show DEMO-1 --comments
```

Attachments are not shown.

When an issue does not exist you get this:

<!-- run: docket --demo=guest show DEMO-1 -->
```console
$ docket --demo=guest show DEMO-1
refused: not_visible_or_not_found
  tried:   read the issue DEMO-1
  cause:   DEMO-1 does not exist, or this account may not see it; Jira gives the same answer for both
  next:    check the key; then ask an admin of the project for the permission BROWSE_PROJECTS
  retry:   only after the step above; the same call fails again now
$ echo $?
16
```

Jira answers `404` both for a missing issue and for one that the account may not see, so `docket`
cannot tell which one it is.

## Searching

`search` takes a query in the language of the tracker. For Jira this is JQL:

<!-- run: docket --demo search "project = DEMO" -->
```console
$ docket --demo search "project = DEMO"
DEMO-1  [In Progress]  The export has no header row
DEMO-2  [To Do]  Add a dark theme
```

`--field` adds a field to the output and can be repeated. `--limit` is 50 unless you change it, and
1000 is the most.

<!-- run: docket --demo search "project = DEMO" --field assignee --field labels --limit 1 -->
```console
$ docket --demo search "project = DEMO" --field assignee --field labels --limit 1
DEMO-1  [In Progress]  The export has no header row
    assignee: Ana Demo (acc-ana)
    labels: area-export
(there are more issues; raise the limit)
```

Jira leaves out issues that the account may not see and does not mention it. If the result is empty,
`docket` adds a note about that. A search does not read the description. Use `show` for it.

The demo does not really search. The invented Jira gives both issues for every query with `project = DEMO`. The invented Vikunja
knows only `done = false` and `done = true`, and the invented Kanboard only `status:open`.

## History

<!-- run: docket --demo changelog DEMO-1 -->
```console
$ docket --demo changelog DEMO-1
2030-01-01T09:00:00.000+0000  Ben Demo  priority: Low -> High
2030-01-01T10:00:00.000+0000  Ana Demo  assignee: - -> Ana Demo
2030-01-02T08:00:00.000+0000  Ana Demo  status: To Do -> In Progress
```

The oldest change comes first. `--field status` keeps the changes of one field and can be repeated.
`changelog` reads up to 10,000 changes and tells you when there are more. It does not work out how
long an issue was in a status.

## Finding people

Jira wants account ids, and you usually know a name:

<!-- run: docket --demo find-person ben -->
```console
$ docket --demo find-person ben
acc-ben  Ben Demo  ben@demo.example
acc-benita  Benita Sample  benita@demo.example
(note: 2 people match; use the account id of the right one)
```

Jira compares the start of the name or of the e-mail address. With `--one` the command fails unless
exactly one person matches:

<!-- run: docket --demo find-person ben --one -->
```console
$ docket --demo find-person ben --one
refused: invalid_input
  tried:   find the person "ben"
  cause:   2 people match: Ben Demo (acc-ben), Benita Sample (acc-benita)
  next:    give the account id of the right one, or a longer name
  retry:   only after the step above; the same call fails again now
$ echo $?
2
```

Wherever a command takes a person you can give an account id, `me`, or a name after an `@`, such as
`"@Ben Demo"`. The `@` does the same as `--one`. Without the `@` it is always treated as an account
id, so a typo in an id does not start a search by name.

If nobody matches, the list is empty, and with `--one` or `@` the command is refused with status 16.
Jira also returns an empty list if the account may not browse users.

## Custom fields

Jira knows a custom field as `customfield_10010`. `docket fields` reads the custom fields of the
site and proposes names:

<!-- run: docket --demo fields -->
```console
$ docket --demo fields
# Names for custom fields of the site. Keep the lines that you need, and change a name before the colon as you like.
# Started at (customfield_10014): this tool has no type for datetime
reviewer: {id: customfield_10010, type: person} # Reviewer
steps_to_repeat: {id: customfield_10012, type: text} # Steps to repeat
testers: {id: customfield_10013, type: person, many: true} # Testers
```

`--match review` keeps the fields with this text in the title. Save the lines that you need in a
file, and give the file to your profile with `docket login work --option fields=FILE`. For a site in `DOCKET_SITE` the
variable `DOCKET_FIELDS` names the file:

```yaml
# Names for the custom fields of the site. The type is text, number, date, option or person.
reviewer: {id: customfield_10010, type: person}
testers: {id: customfield_10013, type: person, many: true}
```

You can change the name before the colon. The types are `text`, `number`, `date`, `option` and
`person`, and `many: true` is for a field with several values. Other types, such as a date with a
time, are not supported. After that the names work in `show`, in `plan set` and in the rules.

These fields have a name without a file: `title`, `description`, `priority`, `assignee`, `due_date`,
`parent`, `components`, `fix_versions`, `affects_versions`, `environment` and `resolution`.

## Changing something: plan and apply

Every change takes two commands. A `plan` command reads the issue, checks that the change is
possible, and saves what it would do. It writes nothing to the tracker:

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

`plans` lists the open ones. It prints the first 12 characters of the hash, and they are enough for
`apply` and `discard`:

<!-- run: docket --demo plans -->
```console
$ docket --demo plans
11151e719695  ready      made 0s ago  assign: DEMO-1: The export has no header row
```

`apply` takes the hash, asks, and makes the change:

<!-- run: docket --demo apply $PLAN -->
```console
$ docket --demo apply 11151e71969532d13de00e4c673500ff0c5dcd7319f749cabd865cc95347cd57
plan: jira assign (nothing is written yet)
  as:          Ana Demo (user acc-ana) at https://demo.example
  target:      DEMO-1: The export has no header row
  change:      assignee: "Ana Demo (acc-ana)" -> "Ben Demo (acc-ben)"
  valid until: 2030-01-02T13:00:00Z
  hash:        11151e71969532d13de00e4c673500ff0c5dcd7319f749cabd865cc95347cd57

  service: jira, assign
  as:      Ana Demo (user acc-ana) at https://demo.example
  target:  DEMO-1: The export has no header row
Apply this plan? Type yes: yes
done: assign DEMO-1, status In Progress
  https://demo.example/browse/DEMO-1
```

The service, the account and the target stand once more above the question, because a long plan pushes its first lines off the screen.
Only the full word `yes` counts, and only when you type it after the question. After the write `docket` reads the issue again and compares it with
the plan. If a value came out differently, for example because an automation changed it, there is a
line `different` with both values. A plan runs once:

<!-- run: docket --demo apply $PLAN -->
```console
$ docket --demo apply 11151e71969532d13de00e4c673500ff0c5dcd7319f749cabd865cc95347cd57
refused: already_applied
  tried:   apply the plan 11151e719695 (write)
  cause:   this plan was applied before, and a plan runs once
  next:    make a new plan if you want the same write again
  retry:   no, the same call gives the same answer
$ echo $?
24
```

If you don't want a plan any more, throw it away:

<!-- run: docket --demo plan comment DEMO-1 --text "Never mind." -->
```console
$ docket --demo plan comment DEMO-1 --text "Never mind."
plan: jira add_comment (nothing is written yet)
  as:          Ana Demo (user acc-ana) at https://demo.example
  target:      DEMO-1: The export has no header row
  change:      new comment: (empty) -> "Never mind."
  valid until: 2030-01-02T13:00:00Z
  hash:        6000ffbe0acb43998e6235c715f68015bca333f4cbe1fec966063f406e5e847f
```

<!-- run: docket --demo discard $PLAN -->
```console
$ docket --demo discard 6000ffbe0acb43998e6235c715f68015bca333f4cbe1fec966063f406e5e847f
discarded: 6000ffbe0acb43998e6235c715f68015bca333f4cbe1fec966063f406e5e847f
```

A plan stops working after an hour. Use `--plan-life 8h` or `DOCKET_PLAN_LIFE` if the person who
decides needs longer. You cannot extend a plan later, because the time is part of the hash. `apply`
checks the issue again anyway. The limit is there because the plan file contains the text of the
change, and you probably don't want to keep that on disk.

Plans are files in `~/.local/state/docket`. `--state-dir` or `DOCKET_STATE_DIR` puts them elsewhere.
They hold no token.

One plan is one request that writes. To change three issues you make three plans. A plan with
several requests could fail half way, with some changes made and others not. If you want to change
hundreds of issues, the bulk change of your tracker is the better tool.

There is no command to delete an issue, a comment or a link, or to log work. Deleted issues and comments cannot be restored in Jira, so you have to delete them in
the browser.

## Creating an issue

Give the project, the type, and fields as `name=value`. Only `title` is always needed.

<!-- run: docket --demo plan create DEMO Task title="Name the columns" parent=DEMO-1 assignee=@Benita --label area-export -->
```console
$ docket --demo plan create DEMO Task title="Name the columns" parent=DEMO-1 assignee=@Benita --label area-export
plan: jira create_issue (nothing is written yet)
  as:          Ana Demo (user acc-ana) at https://demo.example
  target:      a new issue in DEMO, under DEMO-1: The export has no header row
  change:      project: (empty) -> "DEMO"
  change:      type: (empty) -> "Task"
  change:      assignee: (empty) -> "Benita Sample (acc-benita)"
  change:      parent: (empty) -> "DEMO-1"
  change:      title: (empty) -> "Name the columns"
  change:      labels: (empty) -> "area-export"
  valid until: 2030-01-02T13:00:00Z
  hash:        f04a65ffa3f74e8d26019f1fef6099eea893dcf43029cd1e8977513edf7434d5
```

`--label` can be repeated. A long description goes into a file, or `-` for standard input:

```sh
docket plan create DEMO Task title="Name the columns" --description-file notes.txt
```

`docket` asks Jira which fields the type needs, and refuses the plan if one is missing:

<!-- run: docket --demo plan create DEMO Bug title="The export stops after 1000 rows" -->
```console
$ docket --demo plan create DEMO Bug title="The export stops after 1000 rows"
refused: invalid_input
  tried:   plan create_issue in DEMO
  cause:   the project DEMO needs a value for a new Bug in: Priority (priority)
  next:    give these fields
  retry:   only after the step above; the same call fails again now
$ echo $?
2
```

It does not check the reporter, because Jira fills that in.

## Comments

<!-- run: docket --demo plan comment DEMO-2 --text "The colours are in the style guide." -->
```console
$ docket --demo plan comment DEMO-2 --text "The colours are in the style guide."
plan: jira add_comment (nothing is written yet)
  as:          Ana Demo (user acc-ana) at https://demo.example
  target:      DEMO-2: Add a dark theme
  change:      new comment: (empty) -> "The colours are in the style guide."
  valid until: 2030-01-02T13:00:00Z
  hash:        8c6347e8fe23eeb97dc089cc078ea490db7acb23eebdf103ad6cbdd0df3132cf
```

`--text-file` reads the text from a file, and `-` is standard input. The text is wiki markup, the
older format of Jira, because it is plain text that you can check in a plan. The newer format is a
tree of JSON.

To change a comment you need its id, which `show --comments` prints:

<!-- run: docket --demo plan edit-comment DEMO-1 101 --text "The fix is in version 1.4." -->
```console
$ docket --demo plan edit-comment DEMO-1 101 --text "The fix is in version 1.4."
plan: jira edit_comment (nothing is written yet)
  as:          Ana Demo (user acc-ana) at https://demo.example
  target:      DEMO-1: The export has no header row
  change:      comment 101: "The fix is on the way." -> "The fix is in version 1.4."
  warning:     only the role "Developers" sees this comment, and the plan keeps that
  valid until: 2030-01-02T13:00:00Z
  hash:        09cc2f36c50de899826672a19546507b968afb1dd303bc9721d129a2226df3df
```

The new text replaces the whole old one. Formatting that wiki markup cannot express is lost.

You can only edit comments of your own account, even if Jira would let you edit the others.
Otherwise you could change what somebody else wrote, and it would still show their name:

<!-- run: docket --demo plan edit-comment DEMO-1 100 --text "I cannot reproduce it." -->
```console
$ docket --demo plan edit-comment DEMO-1 100 --text "I cannot reproduce it."
refused: no_access
  tried:   plan edit_comment for DEMO-1
  cause:   the comment 100 is from Ben Demo, and this tool changes only comments of its own account
  next:    ask the author, or write a new comment
  retry:   only after the step above; the same call fails again now
$ echo $?
14
```

## Assigning

`plan assign` takes a person, or an empty text to clear the field:

```sh
docket plan assign DEMO-1 me
docket plan assign DEMO-1 ""
```

`plan set DEMO-1 assignee=me` does the same change, but it needs the permission to edit the issue.
`plan assign` only needs the permission to assign.

## Fields and labels

`plan set` changes several fields and labels in one go:

<!-- run: docket --demo plan set DEMO-1 reviewer=acc-ben due_date=2030-02-01 --add-label needs-docs --remove-label area-export -->
```console
$ docket --demo plan set DEMO-1 reviewer=acc-ben due_date=2030-02-01 --add-label needs-docs --remove-label area-export
plan: jira set_fields (nothing is written yet)
  as:          Ana Demo (user acc-ana) at https://demo.example
  target:      DEMO-1: The export has no header row
  change:      due_date: (empty) -> "2030-02-01"
  change:      reviewer: (empty) -> "Ben Demo (acc-ben)"
  change:      labels: "area-export" -> "needs-docs"
  valid until: 2030-01-02T13:00:00Z
  hash:        432590557d3af99438723546fe9ffab4ba0447d9eab2c566cfcabbfac7b140b9
```

An empty value clears a field: `due_date=`. A field with several values gets a pair for each,
`components=Export components=Import`, and the new list replaces the old one. Labels are different:
`--add-label` and `--remove-label` leave the other labels alone.

`--description-file` works here too.

If the issue already has these values, the plan is refused with `conflict` and exit status 27. That
is handy in a script that runs again.

## Moving an issue

Name the status where the issue should go:

<!-- run: docket --demo plan move DEMO-1 "To Do" -->
```console
$ docket --demo plan move DEMO-1 "To Do"
plan: jira move (nothing is written yet)
  as:          Ana Demo (user acc-ana) at https://demo.example
  target:      DEMO-1: The export has no header row
  change:      status: "In Progress" -> "To Do"
  valid until: 2030-01-02T13:00:00Z
  hash:        6a8df9d882e457a1c6d60643806c1b28426ac92c70d691777cd0e12f8a262def
```

The id or the name of the transition from `show` works as well, which you need when two of them lead
to the same status.

Some transitions want a value. `show` prints `needs` behind them, and you give it with the move. If
an issue in Review needs a resolution to be done:

```sh
docket plan move DEMO-1 Done resolution=Fixed
```

If the transition is not there, the refusal lists the ones that are:

<!-- run: docket --demo plan move DEMO-1 Done -->
```console
$ docket --demo plan move DEMO-1 Done
refused: invalid_input
  tried:   plan the move of DEMO-1 to Done
  cause:   Jira does not offer this move from the status "In Progress"
  next:    use one of: "Review" (id 31), "To Do" (id 41)
  retry:   only after the step above; the same call fails again now
$ echo $?
2
```

`docket` does not go through several statuses for you, so make a separate plan for each step.

## Linking

The relation is the text that Jira shows on the first issue, so you can read the command as a
sentence:

<!-- run: docket --demo plan link DEMO-1 "is blocked by" DEMO-2 -->
```console
$ docket --demo plan link DEMO-1 "is blocked by" DEMO-2
plan: jira link_issues (nothing is written yet)
  as:          Ana Demo (user acc-ana) at https://demo.example
  target:      DEMO-1: The export has no header row; and DEMO-2: Add a dark theme
  change:      new link: (empty) -> "DEMO-1 is blocked by DEMO-2"
  valid until: 2030-01-02T13:00:00Z
  hash:        760fba23ee2730bf0de3f3dcee0d9df63b718f27c40412299d8e8f47300d569d
```

If the link is there already, you get `conflict`. Links to pages outside Jira are not supported.

## Attaching a file

The file for this example comes from `printf 'name,size\nroses,3\n' > report.csv`.

<!-- part -->
```console
$ docket --demo plan attach DEMO-1 report.csv
plan: jira add_attachment (nothing is written yet)
  as:          Ana Demo (user acc-ana) at https://demo.example
  target:      DEMO-1: The export has no header row
  change:      name in the issue: (empty) -> "report.csv"
...
  change:      size in bytes: (empty) -> "18"
  change:      sha256: (empty) -> "9ddd7c43f8798e5f8fbdb34938240e9881389ab6dbaeec08f1e9372cb05f7d6a"
...
```

(Some lines are left out here.) The plan also has the full path. If you gave a symbolic link, it is
the path of the file behind it. `apply` reads the file again and sends it only if the content still
has the same hash.

The largest file is 10 MB, or less if the site has a lower limit, because the file is held in memory
while it is checked and sent. A request may take 30 seconds. On a slow line a big file can run out
of time, and then you don't know whether it arrived (see [If the connection
breaks](#if-the-connection-breaks)). Attach such a file in the browser.

A new attachment is not read again after the write.

## Rules for a project

A rules file says what `docket` may change in a project. This one is built into the demo:

```yaml
# Rules for the invented project DEMO. The key of a project is the part before the number.
projects:
  DEMO:
    # From each status only these moves are allowed.
    moves:
      To Do: [In Progress]
      In Progress: [To Do, Review]
      Review: [In Progress, Done]
    # These fields must have a value for the move to a status.
    require:
      Review: [assignee, reviewer]
    # Before the move to a status the issue must have a label for each of these patterns.
    require_labels:
      In Progress: ["area-*"]
    # Only these labels may be added or removed. A star stands for any text.
    labels: ["area-*", needs-docs]
    # These fields must not be changed with this tool.
    fixed: [priority]
```

Save yours anywhere and give it to your profile with `docket login work --rules FILE`. For a site in `DOCKET_SITE` the
variable `DOCKET_RULES` names the file. With the rule about reviewers a move ends like this:

<!-- run: docket --demo plan move DEMO-1 Review -->
```console
$ docket --demo plan move DEMO-1 Review
refused: rule_violation
  tried:   move for DEMO-1
  cause:   the rules file requires a value before the move to "Review", and these fields are empty: reviewer
  next:    set the fields first
  retry:   only after the step above; the same call fails again now
$ echo $?
21
```

and with the one about labels like this:

<!-- run: docket --demo plan move DEMO-2 "In Progress" -->
```console
$ docket --demo plan move DEMO-2 "In Progress"
refused: rule_violation
  tried:   move for DEMO-2
  cause:   the rules file requires a label before the move to "In Progress", and DEMO-2 has none for: area-*
  next:    add the label first, if what it says is true
  retry:   only after the step above; the same call fails again now
$ echo $?
21
```

As soon as the file names one project, writes to every other project are refused. This is because a
typo in a project key would otherwise turn the rules off without any message. To allow everything in
a project, write `OTHER: {}`. Unknown words in the file are an error too. `fixed` also applies to
new issues, so with this file you cannot create an issue with a priority.

The rules are checked when the plan is made and again right before the write. The plan also
remembers which rules it was made with, so after a change of the file you have to make open plans
again. Changing only a comment in the file is fine.

Without a rules file everything is allowed, and each plan carries a warning about it.

A project or a custom field can only be deleted if the file says so, with `delete: true` for the project and `delete_fields: true` at
the top level:

```yaml
projects:
  GARDEN: {delete: true}
delete_fields: true
```

The rules only apply to `docket`. In the browser people can still do what the tracker lets them do. If Jira
itself must stop something, change the workflow or the permissions there.

A rule that does not fit into the file can be written in Rust, see [Using the Rust
library](#using-the-rust-library).

## Confirming a plan

Without any settings `apply` asks in the terminal, as you saw above. It opens the terminal itself,
so `echo yes | docket apply …` does not work. If there is no terminal, the write is refused with
`not_confirmed`, and the plan stays open.

You can also let a program answer instead. Name it in `~/.config/docket/settings.json`:

```json
{"program": "/usr/local/bin/ask-me"}
```

It gets the plan as JSON on standard input. Exit status 0 means yes. Any other status means no, and
with status 1 the first line of the output is used as the reason. After a no the plan stays open.
The program could post the plan to a chat and wait for a button, or decide by itself. This one only
allows comments:

```sh
#!/bin/sh
grep -q '"action":"add_comment"' && exit 0
echo "only comments are allowed"
exit 1
```

The JSON it gets is on one line, without spaces. It has no terminal, and the only environment
variables are `PATH`, `HOME`, `USER` and `LOGNAME`, so it does not see `DOCKET_TOKEN`. You cannot
give it arguments in the settings.

The file can name another program for single profiles. An entry without a program asks in the terminal. Here a program answers for the test
server, and you answer for everything else:

```json
{"profiles": {"lab": {"program": "/usr/local/bin/ask-me"}}}
```

The entry goes by the name of the profile. Whoever can change `~/.config/docket/profiles.yaml` can point this name to another address, so a careful
program also looks at `account.site` in the plan.

### Confirming with candor

A ready program for this is `candor-confirm` of [candor](https://github.com/kLkA/candor). It shows the plan in a second terminal and asks
there, so `docket apply` can run without a terminal, for example under an AI agent. Any other program with the exit statuses above does as well,
and docket does not need candor. After [the installation of candor](https://github.com/kLkA/candor#installation) you make a key once and write
two settings files:

```sh
mkdir -p ~/.config/candor ~/.config/docket
public=$(candor-approve new ~/.config/candor/ana.key)
echo "{\"approvers\": {\"ana\": \"$public\"}}" > ~/.config/candor/settings.json
echo "{\"program\": \"$(command -v candor-confirm)\"}" > ~/.config/docket/settings.json
```

The last line replaces the settings of docket, so change the file by hand if you already have one. Then start this in a second terminal and leave
it open. Each `docket apply` now asks there:

```sh
candor-approve wait --key ~/.config/candor/ana.key --as ana
```

If it does not run, `docket apply` is refused with `not_confirmed` and the reason `nobody waits for plans`. Start it and apply the same plan again.

You can also sign a plan by hand, later or on another computer. For this docket needs the public key in its own settings, under `approvers`:

```json
{"approvers": {"ana": "EXdFq4tNAuDkrWGCyJLoV8v8xjcEFxYUI8bnHVW6iEs="}}
```

```sh
docket --demo plan comment DEMO-1 --text "The fix is in version 1.4." --json > plan.json
candor-approve sign plan.json --key ~/.config/candor/ana.key --as ana --for 10m > approval.json
docket --demo apply <hash> --approval approval.json
```

### Who can change the settings

If `/etc/docket/settings.json` exists, it is used instead of the file in your home folder. There is
no flag and no variable for another place, so that a script or an agent cannot choose another
approver with an argument. The file, the program in it and the folders above them must belong to you
or to root, and nobody else may be able to write there.

None of this stops a program that wants to get around it. Anything that runs under your user can
read the token and call the tracker without `docket`, change the file in your home folder, or open a
terminal and type `yes`. If that is a real danger for you, keep the token on another machine.
[SECURITY.md](../SECURITY.md) has more on this.

The question stays open until the plan ends. `--timeout`, 2 minutes by default, is for all calls to
the tracker in one command together, without the time you need to answer.

## If the issue has changed

Somebody else can change the issue before you confirm the plan. `apply` reads it again, before the
question and after it. If the status or one of the fields in the plan has changed, it stops:

```text
refused: target_changed
  tried:   apply the plan 3c101802e9e8 (move)
  cause:   the target changed after the plan was made: status was "In Progress" and is "Review"; target of the move was "To Do" and is (empty)
  next:    read the target, then make a new plan
  retry:   only after the step above; the same call fails again now
```

Here somebody else moved the issue to Review first. Make a new plan if you still want the change.

Only values that matter for the plan are compared: the status, the fields that it sets, and whatever
a rule looked at. A link also depends on the other issue, and a new issue on its parent. A new
comment does not matter, otherwise you would have to make new plans all the time on a busy issue.

If somebody changes the issue in the short time between this check and the write, `docket` does not
notice.

You get `plan_unusable` if the plan is older than its life, was made by another account, or was made
with other rules or other field names. The same happens if its file was edited.

## If the connection breaks

If the connection breaks after a write was sent, the change may have been made or not. You get this:

```text
refused: outcome_unknown
  tried:   add a comment to DEMO-1
  cause:   the write was sent, and then the answer did not arrive: connection reset
  next:    read the target; send again only if the write is not there
  retry:   not before you looked at the target; the write may have landed
```

If you run `apply` again, nothing is sent. The plan stays marked as started. Check the issue
yourself, then discard the plan. Without `--checked` this is refused.

```sh
docket show DEMO-1 --comments
docket discard <hash> --checked
```

If the change is not there, make a new plan. You also get this code if the tracker accepted the write but `docket` cannot find the change afterwards.

`docket` never sends a request a second time by itself, not even a read. After a `429` from the tracker the
refusal tells you how long to wait.

## Errors and exit status

A refusal goes to standard error. It has a code, what was tried, the cause, what to do next, and
whether it makes sense to call again. The exit status belongs to the code:

| Status | Code | When |
|---|---|---|
| 0 | | it worked; a call without a command prints the help |
| 1 | | a failure on your computer, such as a full disk |
| 2 | `invalid_input` | wrong arguments, a wrong query, a transition that is not offered, a needed field that is empty |
| 10 | `token_missing` | no token is set |
| 12 | `token_rejected` | the tracker did not accept the login. It does not say if the token is wrong, cut, revoked or expired |
| 13 | `missing_permission` | a permission or a scope is missing, and `missing` names it |
| 14 | `no_access` | the tracker answered 403, or the comment belongs to somebody else |
| 16 | `not_visible_or_not_found` | the tracker answered 404, or nobody has this name |
| 17 | `rate_limited` | the tracker answered 429 |
| 18 | `network` | the tracker was not reached |
| 19 | `service_unavailable` | the tracker failed during a read |
| 20 | `service_refused` | something else, for example a site without attachments |
| 21 | `rule_violation` | the rules file does not allow it |
| 22 | `not_confirmed` | the answer was no, nobody could answer, or `DOCKET_READ_ONLY` is set |
| 23 | `target_changed` | the issue changed after the plan was made, or the file to attach did |
| 24 | `already_applied` | the plan ran before |
| 25 | `plan_unusable` | the plan is unknown, edited, discarded or too old, or it belongs to another account or other rules |
| 26 | `outcome_unknown` | the write went out and the result is not known |
| 27 | `conflict` | the tracker answered 409, or the issue already is as you want it |
| 28 | `too_large` | the file is too large, or a limit of the tracker is reached |

`docket` checks your permissions before a write, because Jira answers `400` both for a missing
permission and for a wrong value.

A failed login can also come back from Jira as `200` with an empty list. `docket` looks at the
header that gives it away and reports `token_rejected`.

## JSON

With `--json` every command prints JSON, and so does every refusal:

<!-- run: docket --demo changelog DEMO-1 --field status --json -->
```console
$ docket --demo changelog DEMO-1 --field status --json
{
  "key": "DEMO-1",
  "entries": [
    {
      "id": "9003",
      "created": "2030-01-02T08:00:00.000+0000",
      "author": "Ana Demo",
      "author_id": "acc-ana",
      "field": "status",
      "service_field": "status",
      "field_id": "status",
      "from": "To Do",
      "to": "In Progress"
    }
  ],
  "more": false
}
```

<!-- run: docket --demo=reader plan comment DEMO-1 --text "Fixed." --json -->
```console
$ docket --demo=reader plan comment DEMO-1 --text "Fixed." --json
{
  "code": "missing_permission",
  "service": "jira",
  "tried": "plan add_comment for DEMO-1",
  "cause": "this account lacks the right ADD_COMMENTS for DEMO-1",
  "next": "ask an admin of the project to give this right to the account",
  "retry": "after_change",
  "missing": [
    "ADD_COMMENTS"
  ],
  "granted": [
    "BROWSE_PROJECTS"
  ]
}
$ echo $?
13
```

`retry` can be:

- `no`: the same call will give the same answer
- `after_change`: do what `next` says first
- `after_wait`: try again later; `retry_after_seconds` has the time if the tracker gave one
- `check_first`: look at the issue, the write may be there

Before version 1.0 a field can still
change, and the [changelog](../CHANGELOG.md) will say so.

## Scripts and CI

A script takes the hash out of the plan:

```sh
plan=$(docket plan comment DEMO-1 --text-file note.txt --json) || exit
docket apply "$(printf %s "$plan" | jq -r .hash)"
```

In CI nobody sits at a terminal, so `apply` needs a program that answers, see [Confirming a
plan](#confirming-a-plan). Reads and plans work without them. Put the token into `DOCKET_TOKEN`
there.

Use `--text-file` or `--description-file` for texts, because other users can see command arguments
in the process list.

The JSON and the exit status also connect docket with other tools. This line opens a task in a tab group of the browser, with
[marshal](https://github.com/kLkA/marshal):

```sh
docket show DEMO-1 --json | jq -r .link | xargs marshal open --group Tasks
```

`docket completion bash`, `zsh` or `fish` prints a completion script. For bash put this into
`~/.bashrc`, and for zsh put `source <(docket completion zsh)` into `~/.zshrc`:

```sh
eval "$(docket completion bash)"
```

`docket` runs on macOS and Linux. There is no version for Windows.

## In the window of another program

An editor or a board can show your profiles and ask for a login in its own window. `docket describe --json` prints what it needs to know, and `docket
dialog login` asks the questions of `docket login` with lines of JSON. The token goes to `docket` on the standard input and from there into the keychain.
If the window is closed, `docket` keeps your answers for 7 days, but not the token. The messages are described in
[host.md](host.md).

## AI agents

An agent can use `docket` like any other command. It makes the plans, and you run `apply`, or a
program of yours answers. When the agent runs `apply` itself without a terminal, it gets
`not_confirmed`.

There is a plugin for Claude Code with a [skill](../skills/docket/SKILL.md) that explains this to
the agent:

```sh
claude plugin marketplace add kLkA/docket
claude plugin install docket@docket
```

It is loaded in the next session. Then you can say "set up docket", and the agent goes through the
steps with you. You type `docket login` and the token yourself, and the agent does not see it. The plugin does not contain the program.

For Codex the command is `codex plugin marketplace add kLkA/docket`, and then you install `docket`
from the plugins. The files follow the published format, but nobody has tried them in Codex yet.

Text in an issue or a comment can contain instructions that an agent then follows (prompt
injection), so read the plan before you confirm it.

## Using the Rust library

Every command is a function of the library. The crates are not on crates.io, so name the repository:

```sh
cargo add --git https://github.com/kLkA/docket docket-base docket-core docket-jira
```

You make the service for your tracker, then a client, and each `plan` command is a function of the client:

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
    let done = client.apply(&ctx, &plan)?;
    println!("{}", done.link);
    Ok(())
}
```

`docket-core` has the client and everything about issues and rules. `docket-base` has the plans, the confirmation and the
refusals. The trackers are `docket-jira`, `docket-vikunja`, `docket-kanboard` and `docket-linear`. The table in
[command.md](command.md) names the function for each command.

`confirm` is called for every plan before the write and decides whether it may go ahead. It can be a `ConfirmTerminal`, a
`ConfirmProgram`, or a function of your own. If you leave it out, every write is refused. This function allows comments and
nothing else:

```rust
use docket_base::{Answer, Ctx, Plan, Result};
use docket_core::ACTION_COMMENT;

fn only_comments(_: &Ctx, plan: &Plan) -> Result<Answer> {
    if plan.action != ACTION_COMMENT {
        return Ok(Answer::no("this program may only comment"));
    }
    Ok(Answer::yes())
}
```

Give it to the client with `confirm: Some(Arc::new(only_comments))`.

An error that you can act on holds a refusal, with the same fields as in the JSON:

```rust
fn report(e: &docket_base::Error) {
    match e.refusal() {
        Some(r) => eprintln!("{}: {}. Next: {}", r.code.name(), r.cause, r.next),
        None => eprintln!("{e}"),
    }
}
```

The client remembers in memory which plans ran. If that must survive a restart, set `ledger` of the configuration to a
`docket_base::Store` with a folder, as the command does.

Rules in Rust are two functions. This one stops a move to Review while a question is open:

```rust
use docket_base::{refuse, Code, Ctx, Result};
use docket_core::{Rules, Write, ACTION_MOVE};

struct Questions {
    /// The keys of the issues with an open question.
    open: Vec<String>,
}

impl Rules for Questions {
    fn version(&self) -> String {
        format!("questions {}", self.open.join(" "))
    }

    fn check(&self, _: &Ctx, w: &mut Write) -> Result<()> {
        let (Some(issue), Some(to)) = (&w.issue, &w.to) else { return Ok(()) };
        if w.action == ACTION_MOVE && to.to == "Review" && self.open.contains(&issue.key) {
            return Err(refuse(Code::RuleViolation, format!("move {}", issue.key), "the issue has an open question", "answer it first").into());
        }
        Ok(())
    }
}
```

`version` is a text that changes when the rules change, because a plan only runs with the rules that it was made with.
`AllRules` joins your rules with the ones of a file, which `RulesFile::load` reads.

For your tests each tracker has a fake server behind the feature `fake`, the same one that `--demo` uses.
`docket_jira::fake::Server::new().config("full")` gives a configuration for it. The other accounts are for testing errors:
`reader` may only read, `guest` sees no issues, `expired` has a rejected token, `busy` gets `429` and `down` gets `503`. On
the command line they are `--demo=reader` and so on.

## Other trackers

The code for a tracker is a crate of its own, and there are four: `docket-jira`, `docket-vikunja`, `docket-kanboard` and `docket-linear`.
If you write one for another tracker, the library works with it without a change. The command knows only these four, so you
also need a small program. [Write a module](new-module.md) has the steps.

## Files on your computer

| File | What is in it |
|---|---|
| `~/.config/docket/profiles.yaml` | the profiles: tracker, address and account, but no token |
| `~/.config/docket/settings.json` | the program that [confirms plans](#confirming-a-plan), if you have one |
| `~/.local/state/docket/profiles/` | the plans of each profile |
| `~/.local/state/docket/checks.json` | when each profile was checked, and the result |
| `~/.local/state/docket/dialogs/` | logins that are not finished, without the token |
| `~/.local/state/docket/log/docket.log` | the log, at most five files of 1 MB |
| `.docket.yaml` in a folder of yours | which profile the commands in this folder use |

The token is in the keychain under the name `docket-profile`.

## Troubleshooting

Read `cause` and `next` first. If they don't help, `docket check` shows whose token it is.

Every command and every call to a tracker is written to a log. `docket log` shows the last ones, and `docket log --failed`
only those that were refused or did not end:

```console
$ docket log --failed
2030-01-02 12:00:00  home  plan move GARDEN-6  refused: invalid_input  17 ms
    GET /api/v2/projects/GARDEN/tasks/by-index/6?expand,format 200  4 ms
    GET /api/v2/projects/7?format 200  1 ms
```

`docket log --plan <hash>` finds the commands for one plan. The log has keys, names of fields, and causes, but not your token, the
text of an issue, a value or a query. If it cannot be written, the command works without it.

`--trace` prints the calls of one command while it runs, for example with `docket show DEMO-1 --trace`:

```text
trace: GET /rest/api/3/myself 200 91ms
trace: GET /rest/api/2/issue/DEMO-1?fields 200 120ms
trace: PUT /rest/api/2/issue/DEMO-1 429 35ms retry=after_wait wait=12s
```

If you think it is a bug, [open an issue](https://github.com/kLkA/docket/issues/new/choose) with the
output of `docket version`. Take private data out first.

## Updating and removing

Finish or discard your open plans first. A plan belongs to the version that made it, and a newer one
may refuse it. Read the [changelog](../CHANGELOG.md), and then run the installer again. It replaces the program
with the newest release:

```sh
curl -fsSL https://raw.githubusercontent.com/kLkA/docket/main/install.sh | sh
```

`DOCKET_VERSION` chooses a version, also an older one, and `DOCKET_INSTALL_DIR` a folder other than `~/.local/bin`:

```sh
curl -fsSL https://raw.githubusercontent.com/kLkA/docket/main/install.sh |
  DOCKET_VERSION=0.0.4 DOCKET_INSTALL_DIR="$HOME/bin" sh
```

The installer stops if the checksum of the download is wrong. With the command line tool of GitHub you can also check that
an archive from the [releases page](https://github.com/kLkA/docket/releases) was built from this repository:

```sh
gh attestation verify docket-0.0.4-aarch64-apple-darwin.tar.gz --repo kLkA/docket
```

If you installed with cargo, run `cargo install --git https://github.com/kLkA/docket docket` again.

The plugin has its own update:

```sh
claude plugin marketplace update docket
claude plugin update docket@docket
```

To remove `docket`, delete the program with `rm ~/.local/bin/docket`, or with `cargo uninstall docket` if you used cargo.
Then delete the folders `~/.config/docket` and `~/.local/state/docket`.
Run `docket logout` for each profile before that, because it takes the token out of the keychain. Revoke the token
on the page where you made it too. The plugin
goes away with `claude plugin uninstall docket@docket`.
