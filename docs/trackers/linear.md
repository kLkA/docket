# Linear

**This module was built from the public documentation of Linear. Nobody has tried it on a real Linear workspace yet.** The tests use an
invented server that follows the same documentation. Start with reading, and make your first changes in a team for tests. [What to try
first](#what-to-try-first) has a list. If something is different in your workspace, [tell us](https://github.com/kLkA/docket/issues/new/choose).

You can try it without a workspace:

<!-- run: docket --demo=linear show GARDEN-1 -->
```console
$ docket --demo=linear show GARDEN-1
GARDEN-1: The hose leaks
https://linear.app/demo/issue/GARDEN-1
  -, status In Progress, updated 2030-01-02T10:00:00Z
  reporter: Ben Demo (00000000-0000-4000-8000-000000000002), created 2030-01-01T08:00:00Z
  labels: needs docs
  assignee: Ana Demo (00000000-0000-4000-8000-000000000001)
  due_date: -
  estimate: -
  linear_project: -
  parent: -
  priority: High
  can move to "Triage" ("Triage", id 00000000-0000-4000-8000-000000000050)
  can move to "Todo" ("Todo", id 00000000-0000-4000-8000-000000000051)
  can move to "In Review" ("In Review", id 00000000-0000-4000-8000-000000000053)
  can move to "Done" ("Done", id 00000000-0000-4000-8000-000000000054)
  can move to "Canceled" ("Canceled", id 00000000-0000-4000-8000-000000000055)

Water runs out at the tap.
```

## Logging in

Make a personal API key in the browser under Settings, Account, [Security & access](https://linear.app/settings/account/security).
Members can do this only if an admin allows it. Then:

```sh
docket login work --tracker linear --address https://linear.app/example --option permissions=read,write
docket check --project GARDEN
```

- **The address** is the first part of what you see in the browser: `https://linear.app/` and the name of the workspace. The key itself goes
  only to `https://api.linear.app`. If the key belongs to another workspace, the login is refused.
- **The permissions** are the ones that you chose for the key: `full`, `read`, `write`, `admin`, `issues:create` or `comments:create`,
  several with a comma. Linear does not tell them to a program. If you leave the option out, `check` says `unknown`, and
  each plan has a warning. The option gives the key no rights.

| The key may | Permission that is enough |
|---|---|
| read, search, history | every key |
| create and change issues, assign, move, attach | `write` or `issues:create` |
| comment | `write` or `comments:create` |
| link issues, change an own comment | `write` |
| create, change and delete a team, change its statuses | `admin`, and the role of your account must allow it |

## Keys, statuses and fields

| In docket | In Linear |
|---|---|
| project | team. The key is the identifier of the team, such as `GARDEN` |
| issue | issue, with a key such as `GARDEN-1` |
| status | status of the team; docket offers all of them |
| person | the id of the user; a name after `@` or `me` works too |
| label | label of the team or of the workspace. It must exist, and the letters must be the same |
| link | `blocks`, `is blocked by`, `is related to`; an issue also shows `is a duplicate of` and `is duplicated by` |
| text | Markdown |

A project of docket is a team, because the key and the statuses of an issue belong to its team. The project of Linear is the
field `linear_project`. [More about this choice](../design-second-tracker.md#6-the-fourth-tracker-linear).

| Field | Value |
|---|---|
| `title`, `description` | text |
| `assignee` | one person |
| `priority` | `Urgent`, `High`, `Medium`, `Low`, or empty |
| `estimate` | a whole number from 0 to 64. Linear takes the nearest one of the scale of the team, and `apply` then names the difference |
| `due_date` | a date |
| `parent` | the key of another issue |
| `linear_project` | the name of a project of Linear that the team has |

If the team wants a priority before an issue leaves the triage, give it with the move:

```sh
docket plan move GARDEN-2 Todo priority=Low
```

## Searching

```sh
docket search 'leaking hose'
docket search '{"team": {"key": {"eq": "GARDEN"}}, "state": {"type": {"eq": "started"}}}'
```

A text goes to the search of Linear, which allows 30 calls in a minute. A query that starts with `{` is a
[filter](https://linear.app/developers/filtering) of the API, an `IssueFilter` in JSON. Archived issues are not found, but `show` can read one.

## Attaching a file

Linear needs three requests: a place for the file, the upload, and the attachment on the issue. The issue changes only with the last one.
If an earlier one fails, nothing is on the issue, and the file can stay in the storage of Linear without a link to it.

## Teams

```sh
docket plan project-create GARDEN title="The garden"
docket plan status-add GARDEN "In Review"
```

Linear wants a type and a color for a new status. docket makes a gray one of the type `started`, and the type cannot change later.

A deleted team can be restored for 30 days, and after that its issues are gone too.

## What does not work

- custom fields, because Linear has none
- deleting or archiving an issue, because docket does this in no tracker. An archived issue and a retired team are only for reading in docket
- making a duplicate link, because Linear also closes the issue then, and the plan could not show that
- a second link between the same two issues, because Linear can replace the first one
- making a label, and cycles, milestones, templates and sub-teams
- the text of an old description: `changelog` says only that it changed
- a login with OAuth in the command. A Rust program can use an access token with `oauth` of `docket_linear::Config`

## Where each fact comes from

All pages were read on 2026-12-27. "Schema" is the [public schema](https://github.com/linear/linear/blob/master/packages/sdk/src/schema.graphql)
in the repository of the SDK of Linear. A test compares each request with a copy of the part that docket uses.

| docket | Call of the API | Source |
|---|---|---|
| every command | `POST https://api.linear.app/graphql` | [GraphQL](https://linear.app/developers/graphql) |
| the key | header `Authorization: <key>`; for OAuth `Authorization: Bearer <token>` | [GraphQL](https://linear.app/developers/graphql) |
| `login`, `check` | `viewer`, `organization { urlKey }`, `administrableTeams` | schema; the permissions: [API and webhooks](https://linear.app/docs/api-and-webhooks), [OAuth](https://linear.app/developers/oauth-2-0-authentication); the roles: [members and roles](https://linear.app/docs/members-roles) |
| `show` | `issue(id:)`, which takes `GARDEN-1` | [GraphQL](https://linear.app/developers/graphql), schema |
| `show --comments` | `issue { comments }`, `comment(id:)` | schema |
| `search` | `issues(filter:)`, `searchIssues(term:)` | [filtering](https://linear.app/developers/filtering), schema |
| `changelog` | `issue { history }` | schema |
| `find-person` | `users(filter:)`, `user(id:)` | schema |
| `project list`, `project show` | `teams`, `team { states }` | schema |
| `plan create` | `issueCreate` | [GraphQL](https://linear.app/developers/graphql), schema |
| `plan set`, `assign`, `move` | `issueUpdate`, with `addedLabelIds`, `removedLabelIds` and `stateId`; `issueLabels` | [GraphQL](https://linear.app/developers/graphql), schema |
| `plan comment`, `edit-comment` | `commentCreate`, `commentUpdate` | schema |
| `plan link` | `issueRelationCreate` | schema |
| `plan attach` | `fileUpload`, a `PUT` to the signed address with the given headers, `attachmentCreate` | [file upload](https://linear.app/developers/how-to-upload-a-file-to-linear), [attachments](https://linear.app/developers/attachments), schema |
| `plan project-create`, `project-set`, `project-delete` | `teamCreate`, `teamUpdate`, `teamDelete` | schema; 30 days: [teams](https://linear.app/docs/teams) |
| `plan status-add`, `status-rename` | `workflowStateCreate`, `workflowStateUpdate` | schema |
| long lists | `first`, `after`, `pageInfo { hasNextPage endCursor }`; 50 entries by default, at most 250 | [pagination](https://linear.app/developers/pagination), schema |
| `rate_limited` | the code `RATELIMITED`, `Retry-After`, `X-RateLimit-Requests-*`, `X-RateLimit-Endpoint-Requests-*`, `X-RateLimit-Complexity-*` with the reset time in milliseconds | [rate limits](https://linear.app/developers/rate-limiting) |
| the size of a query | at most 10,000 points | [rate limits](https://linear.app/developers/rate-limiting) |
| other errors | the list `errors`, also with the status 200 | [GraphQL](https://linear.app/developers/graphql); the types: [error.ts](https://github.com/linear/linear/blob/master/packages/sdk/src/error.ts) of the SDK |

## What the documentation does not say

- **The codes of errors**, except `RATELIMITED`. docket uses the types that the SDK of Linear knows, such as `forbidden` and `invalid input`.
- **How a missing issue looks.** The schema says that the query fails. docket takes an error at this place of the answer as "missing or
  hidden". It cannot tell the two apart, and an error of another cause can look the same. So the refusal has the text of Linear too.
- **The permissions of a key.** No call tells them, so the option `permissions` exists.
- **Which permission links and changes of a team need.** docket says `unknown` when only the smaller one is there.
- **If a member who is not in a public team can write there.** docket does not refuse it.
- **The form of the identifier of a team.** docket takes capital letters and digits, with a letter first.
- **If Linear stores Markdown as it was sent.** If it changes a text, `apply` names the difference, and the change is there.
- **The largest file.** Linear says only that the plan of the workspace has a limit.
- **The address of the page of a team.** `project show` links to the workspace.
- **If the key of an issue that moved to another team still works.**

## What to try first

With a key that may only read:

1. `docket login`, then `docket check --project <TEAM>`: the form of the key, the name of the workspace, and your rights.
2. `docket show <KEY> --comments` for an issue with labels, a parent, links and many comments, and compare it with the browser. Then
   `docket changelog <KEY>`.
3. `docket show <TEAM>-999999`: the refusal must be `not_visible_or_not_found`.
4. `docket search` with a text and with a filter, and with a wrong name in the filter.
5. A plan and `docket apply` with this key and without the option `permissions`: the refusal must be `no_access`, and nothing may change.

With a key that may write, in a team for tests:

1. A comment with lists, a link and code. Look at the lines `different` after `apply`.
2. `plan set` with each field, once with a value and once empty, and with a label.
3. `plan move`, `plan link` in both directions, and `plan create` with a parent.
4. `plan attach` with a small file, and open it in the browser.
