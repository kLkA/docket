# Command reference

The [guide](guide.md) explains the commands with examples.

<!-- run: docket help apply -->
```console
$ docket help apply
usage: docket apply <hash> [flags]

make the change of a plan, after a confirmation

flags:
  --approval string  file with the signed approval of a person, - for standard input
  --profile string   use this profile and not the one of the folder or the default one

example:
  docket apply 4a92b0597e2eabd608c99c9ecd8f884f4a121890fd9f7a4d999d09500ae8c861

docket --help names the flags of every command, such as --json.
```

`--approval` takes a yes that a person signed with an Ed25519 key. Their public key stands in
[settings.json](guide.md#confirming-a-plan), in base64: `{"approvers": {"ana": "..."}}`. docket checks such a signature. It has no command
that makes one, and the documentation of `docket_base::Approval` says which bytes are signed.

The permissions are the ones of Jira. `docket check` names them for the other trackers.

| Command | Function of the library | Permissions |
|---|---|---|
| `login [profile] [--tracker T] [--address URL] [--account A] [--with-token \| --token-command C] [--project KEY] [--rules FILE] [--option name=value]` | | none; it reads the account |
| `describe [--check [--profile P]]` | | none; what docket is and which profiles it has, for a program that shows it |
| `dialog <login \| login-again> [--resume ID]` | | none; the login for a program that asks the person in its own window |
| `status` | | none |
| `switch <profile>`, `logout <profile>` | | none |
| `log [--failed] [--plan HASH] [--limit N]` | | none |
| `check [--project KEY] [--need a,b]` | `Client::check` | none |
| `project list` | `Client::projects` | none |
| `project show [project]` | `Client::project` | `BROWSE_PROJECTS` |
| `show <key> [--comments]` | `Client::show` | `BROWSE_PROJECTS` |
| `search <query> [--limit N] [--field F]` | `Client::search` | `BROWSE_PROJECTS` |
| `changelog <key> [--field F]` | `Client::changelog` | `BROWSE_PROJECTS` |
| `field list [--project KEY]` | `Client::custom_fields` | none |
| `fields [--match TEXT]` | `docket_jira::Service::custom_fields` | none; only for Jira, it proposes names for the file with the fields |
| `find-person <name> [--one]` | `Client::find_people`, `Client::one_person` | the global permission to browse users and groups |
| `plan create <project> <type> title=... [field=value ...] [--label L] [--description-file FILE]` | `Client::plan_create` | `CREATE_ISSUES`, and `ASSIGN_ISSUES` with an assignee |
| `plan comment <key> --text T` | `Client::plan_comment` | `ADD_COMMENTS` |
| `plan edit-comment <key> <id> --text T` | `Client::plan_edit_comment` | `EDIT_OWN_COMMENTS` or `EDIT_ALL_COMMENTS` |
| `plan assign <key> <person>` | `Client::plan_assign` | `ASSIGN_ISSUES` |
| `plan link <key> <relation> <key>` | `Client::plan_link` | `LINK_ISSUES` |
| `plan set <key> field=value ... [--add-label L] [--remove-label L] [--description-file FILE]` | `Client::plan_edit` | `EDIT_ISSUES`, and `ASSIGN_ISSUES` for the assignee |
| `plan move <key> <status> [field=value ...]` | `Client::plan_move` | `TRANSITION_ISSUES` |
| `plan attach <key> <file>` | `Client::plan_attach` | `CREATE_ATTACHMENTS` |
| `plan project-create <key> title=... [description=...] [name=value ...]` | `Client::plan_create_project` | `ADMINISTER` |
| `plan project-set <project> [title=...] [description=...]` | `Client::plan_edit_project` | `ADMINISTER_PROJECTS` |
| `plan project-delete <project>` | `Client::plan_delete_project` | `ADMINISTER`, and `delete: true` in the rules |
| `plan status-add <project> <title>` | `Client::plan_add_status` | not in Jira |
| `plan status-rename <project> <status> <new title>` | `Client::plan_rename_status` | not in Jira |
| `plan field-create <title> <type> [--many]` | `Client::plan_create_field` | `ADMINISTER` |
| `plan field-attach <project> <id>`, `plan field-detach <project> <id>` | `Client::plan_attach_field`, `Client::plan_detach_field` | `ADMINISTER` |
| `plan field-delete <id>` | `Client::plan_delete_field` | `ADMINISTER`, and `delete_fields: true` in the rules |
| `apply <hash> [--approval FILE]` | `Client::apply` | the same as the plan |
| `plans` | `docket_base::Store::list` | none |
| `discard <hash> [--checked]` | `docket_base::Store::discard`, `discard_checked` | none |
| `completion <bash \| zsh \| fish>` | | none; it prints a script for the Tab key |
| `version`, or the flag `--version` | | none; it works without a site and a token |

The fields depend on the tracker, and `docket show` lists them. In Jira they are `title`, `description`, `priority`, `assignee`, `due_date`, `parent`, `components`, `fix_versions`,
`affects_versions`, `environment`, `resolution`,
and the custom fields that have a [name](guide.md#custom-fields). `components`, `fix_versions` and `affects_versions` take several values. A person is an
account id, `me`, or a name after `@`. An empty value clears a field. `plan comment` and
`plan edit-comment` also take `--text-file FILE` (`-` is standard input), and `plan create` and `plan set` take
`--description-file FILE`, so a long text is not in the list of processes. Texts use the format of the tracker: wiki format in Jira, Markdown in Vikunja, Kanboard and Linear.

Every command that works with a tracker takes `--profile NAME`; see [Profiles](guide.md#profiles). Flags for every command: `--json`, `--trace`, `--timeout`, `--state-dir`, `--plan-life`, `--demo`. A
plan works for one hour; `--plan-life 8h` changes it, and in the library `Config::plans`. `docket --help`
lists everything, `docket plan move --help` explains one command with examples, and `docket plan` lists the plan commands.
To complete commands and flags with the Tab key, put this line into `~/.bashrc`; for zsh it is `source <(docket completion zsh)`:

```sh
eval "$(docket completion bash)"
```

## Variables

| Variable | Meaning |
|---|---|
| `DOCKET_PROFILE` | name of the [profile](guide.md#profiles), the same as `--profile` |
| `DOCKET_SITE`, `DOCKET_EMAIL` | an address and an account without `docket login`. They make the profile `environment`. For Jira, without an e-mail the token goes out as a bearer token |
| `DOCKET_TRACKER` | the tracker of `DOCKET_SITE`; empty means `jira` |
| `DOCKET_TOKEN_COMMAND`, `DOCKET_TOKEN` | command that prints the token of `DOCKET_SITE`, or the token itself |
| `DOCKET_API_URL` | the address of the API gateway, for a Jira token with scopes |
| `DOCKET_RULES` | file with the [rules](guide.md#rules-for-a-project) of the projects of `DOCKET_SITE` |
| `DOCKET_FIELDS` | file with the names of the [custom fields](guide.md#custom-fields) of `DOCKET_SITE` |
| `DOCKET_READ_ONLY` | any value: no write leaves the program, for all profiles. A plan can still be made. It protects from a mistake: who starts the program can take it away. In the library it is `read_only` of the configuration of a tracker |
| `DOCKET_STATE_DIR` | folder for the plans, the same as `--state-dir` |
| `DOCKET_PLAN_LIFE` | how long a new plan works, the same as `--plan-life` |
| `XDG_CONFIG_HOME`, `HOME` | where the file `docket/profiles.yaml` is: `XDG_CONFIG_HOME`, or `.config` in the home folder |

## See the requests

`--trace` prints each request to the tracker on the error output: the method, the path, the names of the parameters, the status, the time
and a retry advice. It never shows the token, a header, a value or the text of an issue. The path holds the key of the issue. In the library
it is `trace` in the configuration of a tracker.

```text
trace: GET /rest/api/3/myself 200 91ms
trace: GET /rest/api/2/issue/DEMO-1?fields 200 120ms
trace: PUT /rest/api/2/issue/DEMO-1 429 35ms retry=after_wait wait=12s
```

`docket` sends no request a second time by itself.
