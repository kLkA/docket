# Four trackers: Jira, Vikunja, Kanboard and Linear

docket works with Jira Cloud, [Vikunja](https://vikunja.io), [Kanboard](https://kanboard.org) and [Linear](https://linear.app) side by side. This page has the
model that they share and the reasons for the choices. The first parts compare Jira, Vikunja and Kanboard, and [part 6](#6-the-fourth-tracker-linear) is about Linear. Vikunja and Kanboard are small, free and run in one container.

The facts come from the documentation, the public source and test servers with Vikunja 2.9.1 and Kanboard 1.2.60.

## 1. The common model

| | Jira Cloud | Vikunja | Kanboard |
|---|---|---|---|
| API | REST | REST, [version 2](https://try.vikunja.io/api/v2/docs) | [JSON-RPC](https://docs.kanboard.org/v1/api/) at `/jsonrpc.php` |
| **Project** | key, name, lead | title, identifier (can be empty) | name, identifier (can be empty) |
| **Issue** and its key | `DEMO-7` | `GARDEN-7`, or `12-7` with the number of the project | `GARDEN-431`, or `12-431`; 431 counts through all projects |
| **State** | a status of a workflow | a bucket of the board, and `done` | a column of the board, and open or closed |
| **Person** | account id | user name | number of the user |
| **Comment** | yes, with an audience | yes, stored as HTML | yes, Markdown |
| **Link** | two texts for each type | 11 kinds, such as `blocking` and `blocked` | two labels for each type |
| **File** | yes | yes, 20 MB by default | yes, in base64 |
| **Label** | words of the site | labels of a user | tags of a project |
| **Field** | standard and custom | standard | standard, and free pairs of name and value |

These nine words are the core. A module must have the project, the issue with its state, and the account. All other parts are optional traits.

| Optional | Jira Cloud | Vikunja | Kanboard |
|---|---|---|---|
| Moves that the tracker limits | yes | no | no |
| Issue types | yes | no | no |
| History with old and new values | yes | no | no; only a list of events of a project |
| Custom fields | yes, with a type | no | pairs of text (`saveTaskMetadata`), see part 4 |
| Search in all projects | JQL | [filter](https://vikunja.io/docs/filters), `done = false && priority >= 3` | one project at a time, [query](https://docs.kanboard.org/v1/user/search/) `column:Review assignee:me` |
| Create, delete a project | yes | yes | yes, and a deletion is final |

**States.** A column or a bucket counts as a state, so "In Review" works in all three: `docket plan move GARDEN-7 "In Review"`. In Vikunja and Kanboard
every move is allowed, and docket offers all other columns. A rules file limits them for writes with docket (`moves`), and it cannot limit a person in the browser.

- Vikunja: a project can have several boards. docket uses the first one with buckets that people fill by hand, unless the profile names another.
  A move into the "done" bucket also sets `done`. Without such a bucket there is one more state, `done`. A project without a board has `open` and `done`.
- Kanboard: closing a task is not a column. A closed task has the state `closed`, and "open again" brings it back to its column.

**The key.** The three forms fit `Info::key`. A project without an identifier gets its number, and both APIs take this number. An identifier made only of digits, or with
characters other than `A-Z`, `0-9` and `_`, is not used. A Kanboard key with a wrong project is refused, and the refusal names the right key.

**Call by call**

| Function or trait | Vikunja, under `/api/v2` | Kanboard |
|---|---|---|
| `account` | `GET /user`; token `tk_...` as a bearer token | `getMe`; user name and a personal token. The token of the whole application (`jsonrpc`) is refused, because it names no person |
| `rights` | `max_permission` of a project (0 read, 1 write, 2 admin), and the scopes of the token from `GET /token/test` | `getProjectUserRole`: viewer, member, manager |
| `issue` | `GET /projects/{project}/tasks/by-index/{index}` | `getTask`, `getTaskTags`, `getAllTaskLinks`, `getColumns` |
| `Searcher` | `GET /tasks?filter=` | `searchTasks` with a project |
| `CommentReader`, `Commenter` | `/tasks/{task}/comments` | `getAllComments`, `createComment`, `updateComment` |
| `Editor` | `PUT /tasks/bulk` with one task: fields, people and labels in one request. A new label is a request before it | `updateTask`: fields and all tags, so a tag that another person adds at the same moment is lost |
| `Mover` | `PUT /projects/{p}/views/{v}/buckets/{b}/tasks` | `moveTaskPosition`, `closeTask`, `openTask` |
| `Creator` | `POST /projects/{project}/tasks` | `createTask` |
| `Linker` | `POST /tasks/{task}/relations` | `createTaskLink`. Only an administrator may list the types of links |
| `Attacher` | `POST /tasks/{task}/attachments`; 201 also when the file was refused, with a list `errors` | `createTaskFile` |
| `Finder` | `GET /users?q=`; a full name is found only if the person allows it | `getAssignableUsers` of the projects that the account sees |
| Errors | a status and a [number](https://vikunja.io/docs/errors) | 401, 403, or the answer `false` without a reason |

The first form of the traits came from Jira, and these differences shaped them: Vikunja and Kanboard have no issue type; their dates have a time; an issue can have several people and
several parents; a comment can come back in another form than it was sent (HTML in Vikunja).

A token of Vikunja without the right scope gets the same 401 as a wrong token. The module then calls `GET /token/test`, which every valid token may call,
and names the missing scope. The answer `false` of Kanboard after a write is a refusal that says that the server gave no reason.

## 2. Profiles

A profile is an address with one account. It has a name. docket can have many, for different trackers or for two sites of one tracker.

```text
docket login home --tracker vikunja --address https://tasks.example.com
docket login board --tracker kanboard --address https://board.example.com --account ana
docket status
docket switch home
docket logout home
```

| Program | What docket takes from it |
|---|---|
| [gh](https://cli.github.com/manual/gh_auth_login) | the words `login`, `status`, `switch`, `logout`; `--with-token` for standard input; the token goes into the keychain |
| [glab](https://docs.gitlab.com/cli/auth/login/) | the token variable is used only for the host that a variable names |
| [kubectl](https://kubernetes.io/docs/concepts/configuration/organize-cluster-access-kubeconfig/) | a name for address and account together; a flag before the current one |
| [aws](https://docs.aws.amazon.com/cli/latest/userguide/cli-configure-files.html) | a command that prints the credentials (`credential_process`) |

**Login** asks for what the flags do not give: tracker, address, account (only if the tracker needs one) and token. It reads the account and
the rights with this token, shows them, and saves only after that. The profile goes into `~/.config/docket/profiles.yaml`. The token goes into
the keychain: `security` on macOS, `secret-tool` on Linux. With `--token-command` docket stores the command and no token.
gh and glab write the token into a plain file when there is no keychain. docket refuses in this case, for example on a Linux server, and
proposes `--token-command` with a password manager. Nothing is saved then.

**Which profile a command uses.** docket uses the profile that you name with `--profile`, with `DOCKET_PROFILE` or in the file
`.docket.yaml` of the folder, in this order. If you name none, it uses the default one, and it refuses a change when the key could also
belong to another profile.

`.docket.yaml` stands in the folder or in one above it, up to the root of the repository. It has two keys, `profile` and `project`. An address
or a command there is an error, because a repository that you cloned must not choose where your token goes or what runs.

A key fits a profile when it has the form of its tracker and, if the profile lists its projects (`login --project DEMO`), when the
project is in the list. If exactly one profile fits, docket uses it. If two fit, a read uses the default one, and a write is refused with
the names of both. If none fits, both are refused.

**The variables.** `DOCKET_SITE` makes a profile with the name `environment`. While it is set, it is the default one. So the variables are enough
for a script or for CI, and a folder with a `.docket.yaml` uses its own profile. `DOCKET_EMAIL`, `DOCKET_API_URL`, `DOCKET_FIELDS`,
`DOCKET_RULES`, `DOCKET_TOKEN` and `DOCKET_TOKEN_COMMAND` belong only to `environment`. A token from a variable never goes to another address.
`DOCKET_READ_ONLY` holds for all profiles.

**What is separate.** Each profile has its own plans and notes about plans that ran (a folder with its name in the state folder), rules file and
names of fields. The plans of `environment` are in the state folder itself. A plan shows the name of its profile and the address, and both are part of its hash.

**Status** lists all profiles with tracker, address, account and whether the token works, and marks the one in use here with the reason, for
example `the file /work/garden/.docket.yaml`. For a script `docket check --profile home` has an exit status for each cause.

The flag `--profile` stands after the command: `docket show GARDEN-1 --profile home`.

## 3. Modules

One program `docket` has all modules that are in this repository. A separate program for each tracker was the other way, and it loses the
profiles side by side. For the command a module is one entry in a table: its name and title, what the login asks for, more settings such as
`fields` for Jira, a function that makes the service, and the fake server for `--demo`.

A module from another repository works in a program of its own: `Client::new(service, config)`. The command cannot load it.

**An ability that is missing.** `check` lists it as `no` with the reason, and a call is refused with the same reason, before any request. The module gives
the reason in `Info::lacks`, for example `changelog: Vikunja keeps no history of a task`. "Do it in the browser" stays for
the rest.

## 4. Projects and custom fields

These traits are optional too. Each function that writes is one request, and it goes through plan and apply.

| Trait | Functions | Command |
|---|---|---|
| `ProjectReader` | `list`, `project` | `project list`, `project show` |
| `ProjectCreator` | `options`, `create` | `plan project-create <key> title=...` |
| `ProjectEditor` | `edit` | `plan project-set` |
| `ProjectRemover` | `loss`, `remove` | `plan project-delete` |
| `StatusEditor` | `add`, `rename` | `plan status-add`, `plan status-rename` |
| `FieldReader`, `FieldEditor` | `read`; `create`, `attach`, `detach`, `notes`, `loss`, `remove` | `field list`, `plan field-...` |

`project list` shows for each project what the key may do there: `read`, `write` or `admin`. A deletion is an action of its own. `loss` reads
what gets lost, and the plan shows it as changes, for example `issues: "214" -> (empty)`, and says until when it can be restored.
The numbers are part of the basis, so a new issue makes the plan old. A rules file must allow a deletion by name (`delete: true`); without a rules file it is refused.

| | Jira Cloud ([projects](https://developer.atlassian.com/cloud/jira/platform/rest/v3/api-group-projects/), [fields](https://developer.atlassian.com/cloud/jira/platform/rest/v3/api-group-issue-fields/), [associations](https://developer.atlassian.com/cloud/jira/platform/rest/v3/api-group-issue-custom-field-associations/)) | Vikunja | Kanboard |
|---|---|---|---|
| List projects | `GET /project/search`, rights from `POST /permissions/project` | `GET /projects?expand=permissions` | `getMyProjects`, `getProjectUserRole` |
| Show one | `GET /project/{key}`; Browse projects | `GET /projects/{id}`; read | `getProjectById`; viewer |
| Create | `POST /project` with type, template and lead; **Administer Jira** | `POST /projects`; every user | `createProject`; manager of the application |
| Delete | `DELETE /project/{key}` into the recycle bin; **Administer Jira** | `DELETE /projects/{id}` with its sub-projects into the trash for 30 days; admin. `GET /projects/{id}/count` gives the loss | `removeProject`, **final**; project manager |
| List fields | `GET /field/search`, `GET /projects/fields` | none | the names that tasks use |
| Create a field | `POST /field`; **Administer Jira** | none | none: a pair exists when a task has it |
| Attach, detach | `PUT` and `DELETE /field/association`; **Administer Jira** | none | none |
| Delete a field | `POST /field/{id}/trash`, can be restored; **Administer Jira** | none | `removeTaskMetadata` for one task |

Administer Jira is a global permission, which a normal user does not have. docket then refuses the plan and names it. `PUT /field/association` also changes every
other project that shares the field configuration, and the API has no way to list them, so the plan has a warning.

**Pairs in Kanboard are not custom fields.** They are text without a type, a list of values or a check. Kanboard does not show them on its own pages
and does not search in them; a plugin can. So a pair is useful for programs, and a person sees it only through docket. A pair gets a name and a type in the file with the
field names, as a field in Jira, and docket checks the type before it writes. `saveTaskMetadata` is a request of its own, so a plan changes either pairs or other fields.

## 5. Choices

| Choice | What is built | Reason | The other way |
|---|---|---|---|
| Name in the keychain | `docket-profile`, one entry for each profile | `docket logout` finds it again | one entry for each address |
| Write with a key that fits two profiles | refused | a wrong guess writes into another tracker | use the default profile |
| Deletion without a rules file | refused | it takes away more than any other plan | a warning in the plan |
| Kanboard password check, 0.3 s for each call | fewer calls | the server does it | read an issue from a copy, which can be old |
| Log | always on, 5 files of 1 MB, without texts | the error to look for has happened already | only with a flag |

## 6. The fourth tracker: Linear

This module was built from the public documentation and the public schema of [Linear](https://linear.app). It was not yet tried on a real workspace.
[Its page](trackers/linear.md) has the source of each call and the open points. This part has only the choices.

| Word of docket | Linear | Reason |
|---|---|---|
| **Project** | team | The key `ENG-123` starts with the key of the team, and each team has its own statuses. The core reads the project from the key, and rules for statuses belong to a project. A project of Linear can belong to several teams, an issue can have none, and it is in no key |
| **Field** `linear_project` | project | The word "project" is taken. A plan that shows "project" twice would confuse a person |
| **State** | status of the team, by its id | A move is `issueUpdate` with `stateId`. The documentation names no limits for a move, so docket offers all other statuses |
| **Priority** | a name and no number | In Linear 1 is the highest and 0 is none. In Vikunja a higher number is more urgent. A name cannot be read in the wrong way |
| **Address** | `https://linear.app/<workspace>` | The API has one address for all workspaces. With that address two workspaces would look like the same profile, and a key of the wrong one would not be found |

- **The permissions of a key are a setting.** Every other module asks the tracker. Linear has no call for it, and a plan should say before the write
  that a right is missing. So the person can name them at the login. Without them the answer is "unknown", and never "yes".
- **A mutation with `success: true` counts as done**, also when the answer has errors, because then only the reading of the result failed. An error of the
  service or an unknown one is `outcome_unknown`.
- **No duplicate link.** `issueRelationCreate` with `duplicate` closes the issue. A plan shows only the link, so it would do more than it shows.
- **No second link between two issues.** Linear replaces a link that is in conflict with the new one, and the documentation does not say which ones are.
- **A label is not made.** In Vikunja docket makes a missing one. In Linear a new label can appear in the whole workspace and needs a right of its own.
- **A file takes three requests.** Only the last one changes the issue, so a plan that ends half done leaves the issue as it was.
- **The fake checks the names.** There is no real server to test against, so the fake server has a part of the schema and refuses a field, an argument or a type that is
  not in it, and a query that costs too much. It cannot show that the real answers look like its own.
