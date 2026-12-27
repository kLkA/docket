# Kanboard

docket needs Kanboard 1.2.60 or later and was tested with that version, for reading and for all changes. You can try it without
a server:

<!-- run: docket --demo=kanboard show GARDEN-31 -->
```console
$ docket --demo=kanboard show GARDEN-31
GARDEN-31: The hose leaks
https://board.example/task/31
  -, status In Progress, updated 2030-01-02T10:00:00Z
  reporter: Ben Demo (2), created 2030-01-01T08:00:00Z
  labels: needs docs
  assignee: Ana Demo (1)
  category: -
  due_date: -
  priority: 2
  reference: -
  score: -
  start_date: -
  can move to "To Do" ("To Do", id 20)
  can move to "In Review" ("In Review", id 22)
  can move to "Done" ("Done", id 23)
  can move to "closed" ("close", id close)

Water runs out at the tap.
```

## Logging in

Open your profile in the browser and choose API, Generate a new token. Your password works too.

```sh
docket login board --tracker kanboard --address https://board.example.com --account anna
docket check --project GARDEN
```

The account is your user name. The user `jsonrpc` from the settings of the server does not work, because it is no person and
could not be the author of a comment.

## Keys, statuses and fields

| In docket | In Kanboard |
|---|---|
| project | project. The key is its identifier, or its number if it has none |
| issue | task. The key is the project and the number of the task, such as `GARDEN-31` |
| status | column of the board, and `closed` for a closed task |
| person | the number of the user |
| label | tag |
| link | internal link, such as `blocks` or `relates to` |

The last column does not close a task. Use `docket plan move GARDEN-31 closed` for that.

The numbers of tasks count through all projects, so the first task of a new project is not number 1.

## Free pairs in place of custom fields

Kanboard has no custom fields. A task can hold pairs of a name and a text, which the API can write. The pages of Kanboard do not
show them. If a program of yours uses them, give them names in a file and log in with `--option pairs=FILE`:

```yaml
estimate: {key: estimate, type: number}
```

docket checks the type, `text`, `number` or `date`, before it writes.

## Searching

```sh
docket search 'status:open assignee:me'
```

This is the search language of Kanboard. docket asks each of your projects in turn.

## New projects

Your account needs the role manager or administrator. The new project has the columns Backlog, Ready, Work in progress and Done.
Kanboard has no trash, so a deleted project is gone for good.

## Speed

Kanboard checks your password or token again for each call. This took about 0.3 seconds on our test server, and one `docket show`
needs about ten calls, so it takes a few seconds.

## What does not work

- `changelog`, because the API does not give the old and the new value of a change
- a server where people log in on the page of another system in front of it
