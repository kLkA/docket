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
