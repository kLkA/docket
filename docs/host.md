# docket in the window of another program

An editor or a board can show the profiles of docket and ask for a new login in its own window. It uses two commands: `docket describe`
and `docket dialog`. This page describes their messages, for the author of such a program. The page calls that program the **host** and
docket the **tool**, because other tools can use the same messages. The version of the messages is 1.0.

A login of a tool is called a **profile**. It has a name, and a tool can have many. Its secret stays with the tool, in the keychain of the computer.
There is no message that gives it back.

In Rust the types are in `docket_base::describe` and `docket_base::dialog`. [host.schema.json](host.schema.json) has the messages as a JSON Schema.

## What a tool is: describe

`<tool> describe --json` prints one object. It makes no network request and reads no secret.

```json
{
  "contract": "1.0",
  "name": "notes", "title": "Notes", "version": "1.2.0",
  "summary": "Read and change notes.",
  "icon": {"mimeType": "image/svg+xml", "text": "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 16 16\">...</svg>"},
  "kinds": [{"id": "cloud", "title": "Notes Cloud"}],
  "abilities": [{"id": "read", "title": "Read notes"}, {"id": "create", "title": "Create notes", "writes": true}],
  "dialogs": [{"id": "login", "title": "Add profile"}, {"id": "login-again", "title": "Reconnect", "needs": "profile"}],
  "profiles": [{"name": "home", "kind": "cloud", "source": "saved", "address": "https://notes.example", "account": "ana@notes.example",
                "state": "connected", "checked": "2030-01-02T10:00:00Z", "default": true}]
}
```

- `name` has small letters, digits, `_` and `-`. The name of a profile has the same form and 31 characters at most.
- `state` is the result of the last check: `connected`, `rejected` (the service did not accept the secret), `unreachable` or `unknown`. `problem`
  can have the cause.
- `source` is `saved`, or `environment` for a profile that comes from variables. A host does not offer to change or remove the second kind.
- `describe --json --check` has the same form and asks the services first. `--profile home` checks only this one.
- `<tool> logout <name> --json` removes a profile and its secret.
- `<TOOL>_PROFILE` names the profile of a process. It is the name of the tool in capitals, with `_` for `-`.

A host gives `describe` 30 seconds. It ignores a field that it does not know. A new minor version only adds fields, and an unknown major version
is refused.

### The icon

1. The view box is `0 0 16 16` or `0 0 24 24`. The text has 4 KB at most, and the root has `xmlns="http://www.w3.org/2000/svg"`.
2. The elements are `svg`, `title`, `g`, `path`, `circle`, `ellipse`, `rect`, `line`, `polyline` and `polygon`. Everything else is refused, also a
   comment.
3. The attributes are the geometry, `fill`, `stroke` and its settings, and `role`. The colours are only `none` and `currentColor`.

The host checks this again, because the text comes from another program. `Icon::check` in `docket_base::describe` does it.

## What a tool asks: dialog

`<tool> dialog login` runs one dialog. Each line on the standard input and output is one JSON object in UTF-8, with 64 KB at most.

```text
host  {"type":"start","contract":"1.0","suggest":{"address":{"value":"https://notes.example","origin":"a file"}}}
tool  {"type":"step","dialog":"k3f9","step":"address","number":2,"of":4,"back":true,"title":"Connect Notes Cloud","questions":[{"id":"address",
       "kind":"text","title":"Address","format":"uri","required":true,"suggested":{"value":"https://notes.example","origin":"a file"}}]}
host  {"type":"answer","step":"address","values":{"address":"https://notes.exampel"}}
tool  {"type":"working","text":"Checking the address"}
tool  {"type":"step","dialog":"k3f9","step":"address", ... ,"errors":{"address":{"code":"not_found","text":"there are no notes"}}}
host  {"type":"secret","step":"token","question":"token","bytes":192}
      and after the new line exactly 192 bytes
tool  {"type":"end","result":"done","profile":"home"}
```

| Message of the host | Meaning |
|---|---|
| `start` | the first line. `profile` names the profile of a dialog that needs one. `suggest` has values with their origin |
| `answer` | the `values` of a step. Each one is a text; `confirm` takes `true` and `false` as text |
| `secret` | the answer of a step that asks for a secret. No `answer` follows |
| `back` | the step before |
| `cancel` | the end. The tool removes what it kept |

| Field of a step | Meaning |
|---|---|
| `dialog` | the id for `--resume` |
| `step`, `number`, `of`, `back` | the name of the step, its place, and whether there is one before it |
| `title`, `about` | the heading, and one short line that names a dialog which is not finished |
| `questions` | what the person answers. A secret stands alone in its step |
| `errors` | `code` and `text` for each question, with the [codes](guide.md#errors-and-exit-status) of a refusal. The key `""` is for the whole step |
| `report` | the result of a check: `account`, and `can` with a `title` and an `answer` |

| Field of a question | Meaning |
|---|---|
| `id`, `kind` | the kind is `choice`, `text`, `secret`, `confirm` or `file` |
| `title`, `description`, `placeholder`, `link` | what the person reads. `link` has a `title` and an https `url` |
| `to` | only for a `secret`: the full address that gets it, as the tool will use it, with 300 characters at most. The host shows it in this step, also after an error |
| `value` | what the person answered before: after a step back, an error or a pause |
| `suggested` | a value from somebody else, with its `origin`. The host shows the origin |
| `default` | used for an empty answer |
| `options` | the answers of a choice, each with `const` and `title` |
| `format`, `required`, `max` | what a host can check before it sends. The tool checks it again |

A tool takes `to` from the client that sends the secret, because an answer can lead to another address, for example of a gateway. A tool without this
field names the address in `about`, and a host refuses a step with neither.

A secret has no `value`, no `suggested` and no `default`. A host that suggests one gets `failed`.

The last line of the tool is `end`. The host reads its `result` and not the exit status:

| `result` | Meaning |
|---|---|
| `done` | everything is stored, and `profile` is the name. Before this nothing is |
| `cancelled` | nothing is stored |
| `paused` | `dialog` is the id. `<tool> dialog login --resume <id>` goes on |
| `failed` | `error` has `code` and `text` |

A dialog pauses when its input closes, and after 10 minutes without a line of the host. The tool then keeps the answers for 7 days in its state
folder, in a file with the mode 0600 and without a secret. After a resume the host sends `start` first. A secret has to be entered again, so the
dialog goes on at the step that asks for it, at the latest.

While a check runs, the tool still listens to `back`, `cancel` and the end of the input, and stops the check. Other lines are dropped in this
time. A check ends after two minutes, or after the time of `--timeout`.

## What a host does with a secret

- It passes the bytes to the standard input of the tool and overwrites its own buffer. They do not go into arguments, variables, a log or a file.
- It does not parse the bytes, and it does not repeat them after an error. The person enters the secret again.
- It starts a tool by its full path and checks who can change the file.

A test should send a known text through the whole way and search for it in every file afterwards.
