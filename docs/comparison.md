# Comparison with other programs

This comparison is based on the documentation of each program on 2026-12-26. The programs were not
run. "Not found" means that it is not in the pages listed under [Sources](#sources), so the program
may still do it. When a line is wrong or old, [tell
us](https://github.com/kLkA/docket/issues/new/choose).

Three of the six can show a request before they send it, and `jc` also shows the old and the new
text for an edit. `jc` is the closest to docket: with `--confirm` it shows the change and asks
before it runs the command. None of the pages mentions saved plans that are approved one by one and
run only once, a check that the Jira issue is still the same, or rules about statuses and fields.

## Before a write

| Program | What a person sees | The question |
|---|---|---|
| docket | old and new value of each field, always | for one stored plan with a hash |
| [jc](https://github.com/hmbldv/jc) | with `--dry-run` or `--confirm`: the request, and for an edit the difference between old and new | `--confirm` asks `y/N` for the command that runs. A dry run and the real run are two commands, and a link between them was not found |
| [jr](https://github.com/sofq/jira-cli) (sofq/jira-cli) | with `--dry-run`: the request as JSON | no question: "Zero prompts, zero interactivity" |
| [atlassian](https://github.com/jjuanrivvera/atlassian-cli) (jjuanrivvera/atlassian-cli) | with `--dry-run`: the same request as a `curl` command | it asks before a delete. `agent guard` writes settings for the program of the agent, so that writes "require approval" there |
| [jira](https://github.com/ankitpokhrel/jira-cli) (ankitpokhrel/jira-cli) | questions for values that you did not give; a view of old and new was not found | not found; its skill tells an agent to confirm changes that the user did not request |
| [acli](https://developer.atlassian.com/cloud/acli/reference/commands/jira-workitem/) (Atlassian) | what a person sees was not found | edit and transition have `--yes`, to confirm "without prompting"; for a new comment no such flag was found |
| [MCP server of Atlassian](https://github.com/atlassian/atlassian-mcp-server) | what a person sees was not found. Single tools show a plan first, such as `updateJiraScreen` | "agent-level confirmation" for a part of the tools; what it covers was not found |

## Repeats, changed issues, rules

| Program | The same write again, or a lost answer | The issue changed in the meantime | Rules of a team |
|---|---|---|---|
| docket | the same plan is refused, also after a lost answer | the plan is refused, and the refusal names the value | a file: allowed moves, needed fields and labels, fixed fields |
| jc | after `429` it tries again by itself, and it does not repeat a write after `502`, `503` or `504`. A guard against a second run was not found | for Confluence pages `--expected-version`; for Jira issues not found | not found |
| jr | its guide for agents says which exit codes to retry. A guard against a second run was not found | an exit code for a conflict that Jira reports; a check of its own was not found | which commands a profile may run, such as `workflow *`; rules about fields or statuses were not found |
| atlassian | "a POST is never re-sent" by the program itself. A guard against a second run was not found | not found for Jira issues | `agent guard` sorts commands into reads, writes and irreversible ones; rules about fields or statuses were not found |
| jira | not found | not found; its skill tells an agent to read the issue first | not found |
| acli | not found | not found | not found |
| MCP server | not found | not found | an admin allows groups of tools; rules about fields or statuses were not found |

## When to use something else

Some things that docket cannot do: `jc` and `atlassian` also cover Confluence, and `atlassian` works
with Jira Data Center. `jira` has an interactive screen for browsing, and it can delete issues, plan
sprints and log work. The MCP server of Atlassian needs no installation and signs in with OAuth.
`acli` can change all issues that a search finds with one command.

## Sources

| Program | Pages |
|---|---|
| jc | [README](https://github.com/hmbldv/jc/blob/main/README.md), [overview](https://github.com/hmbldv/jc/blob/main/docs/OVERVIEW.md), [reference for agents](https://github.com/hmbldv/jc/blob/main/docs/CLAUDE.md), [security](https://github.com/hmbldv/jc/blob/main/SECURITY.md) |
| jr | [README](https://github.com/sofq/jira-cli/blob/main/README.md), [agent integration](https://sofq.github.io/jira-cli/guide/agent-integration.html), [flags](https://github.com/sofq/jira-cli/blob/main/website/guide/global-flags.md), [skill](https://github.com/sofq/jira-cli/blob/main/skills/jira-cli/SKILL.md), [operation policy](https://github.com/sofq/jira-cli/blob/main/skills/jira-cli/references/config.md) |
| atlassian | [README](https://github.com/jjuanrivvera/atlassian-cli/blob/main/README.md), [agent guard](https://github.com/jjuanrivvera/atlassian-cli/blob/main/docs/commands/atlassian_agent_guard.md), [decisions](https://github.com/jjuanrivvera/atlassian-cli/blob/main/DECISIONS.md), [its own comparison](https://github.com/jjuanrivvera/atlassian-cli/blob/main/docs/comparison.md) |
| jira | [README](https://github.com/ankitpokhrel/jira-cli/blob/main/README.md), [skill](https://github.com/ankitpokhrel/jira-cli/blob/main/skills/jira-cli/SKILL.md) |
| acli | the reference of [edit](https://developer.atlassian.com/cloud/acli/reference/commands/jira-workitem-edit/), [transition](https://developer.atlassian.com/cloud/acli/reference/commands/jira-workitem-transition/) and [comment create](https://developer.atlassian.com/cloud/acli/reference/commands/jira-workitem-comment-create/) |
| MCP server | [README](https://github.com/atlassian/atlassian-mcp-server/blob/main/README.md), [supported tools](https://developer.atlassian.com/cloud/rovo-mcp/guides/supported-tools/) |
