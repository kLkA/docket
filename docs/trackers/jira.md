# Jira Cloud

docket works with Jira Cloud. Jira Data Center has a different API for people and for search, so it does not work there.

On a real site docket has only been used for reading so far. Writing has only been tested against the fake server of `--demo`.

## Logging in

Make an API token at <https://id.atlassian.com/manage-profile/security/api-tokens> and give it an end date. Then:

```sh
docket login work --tracker jira --address https://example.atlassian.net --account you@example.com
```

A token with scopes works only through the API gateway of Atlassian. Add
`--option api-url=https://api.atlassian.com/ex/jira/<cloud id>` for it. It needs the scopes `read:jira-user` and
`read:jira-work`, `write:jira-work` to change an issue, `manage:jira-project` to change the title of a project, and
`manage:jira-configuration` for new projects and custom fields.

## Variables

If you do not want a login on the computer, for example in CI, set these:

```sh
export DOCKET_SITE=https://example.atlassian.net
export DOCKET_EMAIL=you@example.com
export DOCKET_TOKEN_COMMAND='pass show jira'
export DOCKET_READ_ONLY=1
```

The token command must finish within two minutes, and it cannot ask you anything in the terminal. You can put the token
itself into `DOCKET_TOKEN`, which wins if both are set.

`DOCKET_READ_ONLY` makes `apply` refuse with `not_confirmed`. Plans still work. It only helps against mistakes, since whoever
starts the program can unset the variable too. The other variables are in the [command reference](../command.md#variables).

## Keys, statuses and fields

| In docket | In Jira |
|---|---|
| project | project, with a key such as `DEMO` |
| status | status of the workflow; `show` lists the transitions that Jira offers to your account |
| field | the standard fields, and custom fields after they got a [name](../guide.md#custom-fields) |
| link | issue link, named by its text, such as `is blocked by` |
| text | the wiki format, which you can check in a plan; the newer format is a tree |

Labels in Jira have no spaces.

## New projects

You need the global permission "Administer Jira".

```sh
docket plan project-create GARDEN title="The garden" template=com.pyxis.greenhopper.jira:gh-simplified-scrum-classic
```

Without `type` and `template` you get a software project with a Kanban board that is managed by the company, and without
`lead` your account is the lead. A deleted project goes into the recycle bin of Jira for 60 days. The statuses come from
workflows, which docket does not change.

## Custom fields of the site

```sh
docket field list
docket field list --project DEMO
docket plan field-create "Steps to repeat" text
docket plan field-attach DEMO customfield_10010
docket plan field-detach DEMO customfield_10010
docket plan field-delete customfield_10010
```

The plans need "Administer Jira" too. `field-attach` also changes every other project with the same field configuration, and
Jira does not say which ones. The last command needs `delete_fields: true` in the rules file, on the same level as
`projects`. Jira keeps the field in its trash for 60 days. For a project that is managed by the team, change the fields in the
browser.

## What Jira answers, and what docket makes of it

| Fact | Source | Effect |
|---|---|---|
| 404 is "not found or the user does not have permission to view it" | API specification | the code is `not_visible_or_not_found` |
| 400 for an edit or a move can also be a missing permission | API specification | the permissions are read before the write |
| Without the permission to move, the list of transitions is empty and there is no error | API specification | the permission is checked before the list |
| A search gives only the issues that the account may see | API specification | an empty result carries a note |
| A failed login can give 200 and an empty body, with the header `X-Seraph-LoginReason` | public issue tracker of the vendor, JRACLOUD-82932 | the header is read before the status |
| 401 is "incorrect or missing" credentials | API specification | an expired token cannot be named, so the code is `token_rejected` |
| The gateway answers 401 with "scope does not match" | public questions of users | the code is `missing_permission` with the documented scope |
| Only an account that may create gets the issue types of a project | API specification | the permission is read before the list |
| The metadata of a type says which fields are required and have no default | API specification | a missing field is refused before the write; the reporter is not checked, because Jira fills it |
| A link that exists already gives 201 again | API specification | the links are read first, and the refusal says that it is there |
| 404 for a new link can mean five different things | API specification | the refusal names all of them |
| The assignee has its own call, which needs no right to edit | API specification | `plan_assign` uses it |
| A search for people without the permission gives an empty list | API specification | the note and the refusal say so |
| A new attachment is a form with the part `file` and the header `X-Atlassian-Token: no-check` | help page of the vendor | both are sent |
| A move can need fields, and `expand=transitions.fields` names them | API specification | a missing value is refused before the write; a field without a name here gives a warning, because the issue can have a value in it |
| 429 has `Retry-After` and `RateLimit-Reason` | page about rate limits | both go into the refusal |

## Choices for Jira

- **Texts use version 2 of the API**, the wiki format, because a person can check it in a plan. Version 3 needs a document tree. A
  search uses version 2 too: version 3 gives a large text as a tree, and then a field with a text looked empty. Permissions and people
  use version 3.
- **The time `updated` is not in a plan.** Jira moves it with every comment, so in a busy issue no plan would live long enough.
- **An edit of a comment sends back who may see it.** The documentation does not say what happens without it.
- **A move reads the transition again.** An admin can give a transition another target, and then `apply` stops with `target_changed`.
- **An answer 409 is `conflict` and not `target_changed`**, because Jira does not say which value changed.
- **A custom field needs its own id, and one id has one name.** With `prio: {id: priority}` a second name could change a field that
  `fixed` protects. A plan holds a hash of the ids, because another id behind the same name would write to another field.

## Not verified

Reading was tried on one real site, first with the Go version on 28 issues, then with the Rust version: tasks, comments, history,
search and people. All 45 answers were equal in both. No write was ever made on a real site. The fake server follows the
public documentation. These points need a check with a real token, and so do the two facts above that come from public questions and
issues:

- The direction of a new link. The specification has the names `inwardIssue` and `outwardIssue` and does not say which one
  shows which text. After the write the tool reads the issue, and a note says when the relation is not there.
- In which of the two projects the permission to link is needed. The tool refuses only when it is missing for both.
- If each required field in the metadata is really required for the API, and what a project managed by a team gives there.
- If a move needs a value again for a required field that the issue has already. The tool lets such a move pass, and then Jira
  can refuse it, and nothing is written.
- The form of a resolution, a component and a version when the site has two with the same name. The tool sends the name.
- What happens to who may see a comment when an edit sends the same value again, mostly for a reply to another comment.
- The settings for attachments (`/rest/api/2/attachment/meta`) and the form of the answer to an upload were not
  compared with the API specification for this version.
- If Jira takes an empty file.
- If the search for people also finds the start of a last name.
