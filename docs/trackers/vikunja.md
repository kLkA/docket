# Vikunja

docket was tested with Vikunja 2.9.1, for reading and for all changes. It uses version 2 of the API, which older servers do not
have. You can try it without a server:

<!-- run: docket --demo=vikunja show GARDEN-1 -->
```console
$ docket --demo=vikunja show GARDEN-1
GARDEN-1: The hose leaks
https://tasks.example/tasks/101
  -, status In Progress, updated 2030-01-02T10:00:00Z
  reporter: Ben Demo (ben), created 2030-01-01T08:00:00Z
  labels: needs docs
  assignee: Ana Demo (ana)
  due_date: -
  end_date: -
  percent_done: -
  priority: 4
  start_date: -
  can move to "To Do" ("To Do", id 40/50)
  can move to "In Review" ("In Review", id 40/52)
  can move to "Done" ("Done", id 40/53)

Water runs out at the tap.
```

## Logging in

Make a token in the browser under Settings, API Tokens. It starts with `tk_`. Give it all permissions of the groups projects,
tasks, labels, comments, attachments and relations, and `users` in the group other. For reading, the ones with "read" are
enough. Then:

```sh
docket login home --tracker vikunja --address https://tasks.example.com
docket check --project GARDEN
```

`check` names each permission that is missing.

## Keys, statuses and fields

| In docket | In Vikunja |
|---|---|
| project | project. The key is its identifier, at most 10 characters, or its number if it has none |
| issue | task, with a key such as `GARDEN-1` |
| status | column (bucket) of the Kanban view; a project without one has `open` and `done` |
| person | user name. Vikunja finds other people only by the whole name |
| link | relation, such as `blocking`, `subtask` or `related` |
| text | HTML inside Vikunja; docket reads and writes it as Markdown |

If a project has several Kanban views, choose one at login with `--option board="Name of the view"`.

A task gets a new number when it moves to another project.

## Searching

```sh
docket search 'done = false && priority > 2'
```

This is the filter language of Vikunja. The search goes through all projects that you see.

## New projects

```sh
docket plan project-create GARDEN title="The garden" parent=HOME
```

The new project has a board with the columns To-Do, Doing and Done. `parent` puts it under another project and can be left
out. A deleted project stays in the trash of Vikunja for 30 days.

## What does not work

- `changelog`, because Vikunja keeps no history of a task
- custom fields, because Vikunja has none
