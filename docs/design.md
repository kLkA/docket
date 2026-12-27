# Design

This page says how docket is built and why. What the four trackers share is in
[design-second-tracker.md](design-second-tracker.md).

## The rules

1. **A read is easy.** It needs no confirmation and no plan.
2. **A write has two steps.** `plan` reads the target and shows the exact change. `apply` takes that plan by its hash, asks for a
   confirmation, and refuses when the target changed.
3. **A refusal explains itself.** It has a code from a fixed list, and it says what was tried, the cause, the next step, and if a
   retry makes sense.
4. **docket does not claim more than the tracker said.** When a tracker gives the same answer for "missing" and "hidden", the code
   is `not_visible_or_not_found`. When a write got no answer, the code is `outcome_unknown`, because the change may be there.

## Shape

![The four layers](layers.svg)

`docket` is a command that starts, answers and ends. Nothing runs in the background. The command writes one log file, and nobody but `docket log` reads it. Each layer uses only the ones under it:

| Layer | Its work | What it does not know |
|---|---|---|
| the command, `docket` | arguments, settings, text or JSON, exit status | how a change is checked or written |
| a module: `docket-jira`, `docket-vikunja`, `docket-kanboard`, `docket-linear` | requests to one tracker, and what each answer means | rules, plans and questions |
| the core, `docket-core` | what an issue is, the rules of a project, what a plan shows, the comparison after a write | which service it works with |
| the base, `docket-base` | the plan and its hash, the yes, the single run, the form of a refusal, the HTTP client | what an issue is |

Each layer is a crate in the folder `crates`. Each module has a fake of its tracker behind the feature `fake`, for tests and for `--demo`.
`docket_core::testing` has the tests that every module must pass, and a small invented service.

- **The core is the way a write is made safe**, and not one API for all trackers. It has no graph of statuses, no schema and no query
  language. The module gives names to choose from, and the core gives the chosen one back.
- **The core does not depend on a module**, and it names no service. Otherwise it would bend to one of them.
- **Small traits and no large one.** `Service` has a function for each ability, such as `mover`, and a module that has the ability gives
  its trait there. A single function for every write would hide what a module can do.
- **One function that writes is one request.** So a plan cannot end half done.
- **The tests of a module are the contract.** The invented service and the four trackers pass the same ones. The invented service has another form of
  keys, statuses, labels and fields, and it has no attachments.

## A write, step by step

1. `plan` reads the target, checks the rights, computes the change, saves the state that it saw, and makes a SHA-256 hash over all of it.
2. `apply` checks the hash, the age, the tracker and the account of the plan.
3. It reads the target again. A difference is `target_changed`.
4. It asks for the confirmation. No answer is a no. The question ends when the plan ends.
5. It checks the age and reads the target once more, because a person may need a long time to answer.
6. It marks the plan as started, and then it sends the write.
7. After a clear refusal of the tracker the plan can run again. After a success it is done. Without a clear answer it is marked as
   unknown, and it never runs again.

Between step 5 and step 6 there is a short time in which a change of another person is not seen. The trackers have no call that writes only
if nothing changed.

## Who may confirm

- **The settings file is the only place that names a confirming program.** A flag or a variable would be simpler, but an agent sets both, so
  it could name a program that always says yes. docket looks for `/etc/docket/settings.json`, then for `~/.config/docket/settings.json`.
  The home folder comes from the user database of the system, because the caller can also set `HOME`.
- **The owner and the mode of the file and of each folder above it count.** Who can write to a folder can replace a file in it.
- **A bad file stops every write.** Going on with the terminal would hide the error.
- **The confirming program gets a fixed environment.** With the `PATH` of the caller it could start another program with the same name.
- **The question goes to the terminal and not to the standard input**, so a text from a pipe cannot answer it.
- **Every value in a plan is shown as foreign text.** Control characters and marks that turn the direction of a text are written out, so a
  title of an issue cannot look like a line of the plan.

This protects from mistakes and from a program that follows the rules. It does not separate two programs of the same user.

## Facts of the API of Jira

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

## Choices

- **Version 2 of the API for texts.** It takes plain text in the wiki format. Version 3 needs a document tree, which a person
  cannot check in a plan. A search uses version 2 for the same reason: version 3 gives a large text as a tree, and then a field
  with a text looked empty. Permissions and people use version 3.
- **A value that cannot be read is not empty.** When the type in the file with the fields is wrong, the field says so, with a short hash.
  So a rule about an empty field and the check for a change stay right.
- **The basis of a plan is the status, the fields that it sets, and what a rule reads.** The time `updated` is not in
  it, because Jira moves it with every comment, and in a busy issue no plan would live long enough. `prepare` names these
  values beside the change itself, so a new write cannot forget them. Directly before the write the change is computed again,
  and a difference from the plan is refused.
- **After the write the issue is read again.** Each value of the plan is compared. A difference is in the result and is no error,
  because an automation can change a value on purpose. When every value is still the old one, the write is not there, and the
  code is `outcome_unknown`: a program that looks only at the exit status must not go on. A service can write a name in its own way,
  so "High" for "high" is no difference.
- **Rules are a trait with a version.** The YAML file is one kind of rules, and it uses only what every program can use. A
  no in the confirmer would be too late and has another code. A value that a rule reads belongs to what the plan depends on.
- **Only own comments can be edited**, also when the account may edit all of them. The text of another person under their name
  is a surprise for them.
- **An edit sends back who may see the comment.** The documentation does not say what happens without it.
- **A name needs `@`.** A plain text is an account id, so a typing error in an id never becomes a search.
- **A relation and not a type of link.** "Blocks" does not say which issue blocks. "is blocked by" does.
- **Rules live in the library, and a plan is tied to them.** A forgotten variable would otherwise switch the rules off for
  the plan or for the write, and nobody would see it. The plan holds the version of the rules, for a file a hash of what they say. The path is not in it, so
  the same file in another folder works.
- **A project that the rules do not name is refused**, and it does not only get a warning. A typing error in a key, or an issue
  that moved to another project, would switch the rules off, and a program that confirms may not look at warnings. To allow a
  project takes one line. A file that names no project says nothing, so there a warning is enough.
- **A custom field needs the id of a custom field, and one id has one name.** With `prio: {id: priority}` a second name could
  change a field that `fixed` protects.
- **The ids of the custom fields belong to the module** and not to the rules. A plan holds a hash of them, because another id behind the
  same name would write to another field.
- **A move reads the transition again.** A transition has an id, and an admin can give it another target. The plan holds the
  target, and a difference is `target_changed`.
- **The plan of an attachment holds the content by its hash.** The path alone is not enough, because the file can change while the
  person thinks. `apply` reads the file into memory, hashes these bytes and sends the same bytes, so there is no moment
  between the check and the upload in which the file can change. This is why the size has a limit.
- **The path in the plan is the real one.** A link `report.csv` to another file would show a harmless name. So the link is
  followed for the plan, the issue gets the name of the file itself, and a link that appears later is refused.
- **409 is `conflict` and not `target_changed`.** Jira does not say which value changed, and `target_changed` names it.
- **A plan must show what it writes.** Everybody can compute a valid hash. `apply` compares the issue in the target first, and
  directly before the write also the changes and the warnings.
- **A note and not an error after the write.** When the write worked and the read after it failed, the result says so. An
  error there would lead to a second write.

## Not verified

This part is about Jira. The module for Linear was built from the documentation and was not yet tried on a real workspace at all;
[its page](trackers/linear.md#what-the-documentation-does-not-say) has the open points.

The fake follows the public documentation. Reading (`show`, `search`, `changelog` and `check`) was tried on one real site of Jira Cloud, on
28 issues. The Rust version read tasks, comments, history, search and people on a real site too, and each of the 45 answers was equal to the one of
the first version in Go. No write was ever made on a real site. The two answers that come from
public questions and issues need a check with a real token.
These points also need one:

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
