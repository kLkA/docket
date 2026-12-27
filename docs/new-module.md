# Write a module

A module lets `docket` work with one more tracker. It is a crate that implements the trait `docket_core::Service`, and it can live in its own
repository. The core needs no change. A good start is `Memory` in
[memory.rs](../crates/docket-core/src/testing/memory.rs), a small service that keeps its issues in memory: copy it and replace each function.

What the core does, so a module must not do it: the plan, the rules, the question, the check that nothing changed, the comparison
after the write, and the choice of a person when several match.

## 1. Make the crate

In this repository it is a folder in `crates`, and the workspace finds it by itself. `crates/docket-vikunja` is an example. Elsewhere:

```sh
cargo new --lib docket-memory
cargo add --git https://github.com/kLkA/docket docket-base docket-core
cargo add --dev --git https://github.com/kLkA/docket docket-core --features fake
```

`docket-core` has the traits and what an issue is. `docket-base` has the refusals, the HTTP client and JSON.

## 2. Describe the tracker

`info` makes no request. This is a part of the one of `Memory`:

```rust,part
        Info {
            name: "memory",
            title: "Memory",
            key: (key, "garden#1"),
            project: (small, "garden"),
```

`key` and `project` are pairs of a function and an example for the refusals. The function for the key gives the project of the key, or
`None` for a text that is no key:

```rust,part
fn key(s: &str) -> Option<&str> {
    let (project, n) = s.split_once('#')?;
    (small(project) && !n.starts_with('0') && !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())).then_some(project)
}
```

`fields` names every field that a write can set, with its kind. `title` and `description` have these names in each module. When the
settings of your module decide what a name means, give a short hash of them in `settings`. Then a plan does not run with other
settings.

## 3. Read

Four functions of `Service` are always needed: `info`, `account`, `rights` and `issue`.

- **`rights` tells what the account can do.** The names of the abilities are in `docket_core::ABILITIES`. Put the names of the rights of the
  tracker into `missing`, because the person has to ask for them. When the tracker does not tell a right, leave the ability out:
  the plan then has a warning.
- **`issue` has every field of `info`**, also an empty one. A value that you cannot read must not look empty, because a rule can ask
  for an empty field.
- **Every error that a person can act on is a refusal** from `docket_base::refuse`, with the name of the tracker. When the tracker gives one
  answer for a hidden and a missing issue, use `Code::NotVisibleOrNotFound`. Use `docket_base::http` for the requests: then the token
  stays out of errors, and `--trace` works.

## 4. Write

Each ability is a small trait. `Service` has a function for each one, and it gives `None` until you write it:

```rust,part
    fn mover(&self) -> Option<&dyn Mover> {
        Some(self)
    }
```

Leave out what the tracker does not have. The core refuses it before a request, and with a sentence in `lacks` of `info` it can say why.

| Trait | Commands | Jira | Vikunja | Kanboard | Linear |
|---|---|---|---|---|---|
| `Searcher` | `search` | yes | yes | yes | yes |
| `CommentReader` | `show --comments` | yes | yes | yes | yes |
| `Historian` | `changelog` | yes | no | no | yes |
| `Finder` | `find-person` | yes | yes | yes | yes |
| `ProjectReader` | `project list`, `project show` | yes | yes | yes | yes |
| `Creator`, `Editor`, `Commenter`, `Mover`, `Linker`, `Attacher` | `plan create`, `set`, `comment`, `move`, `link`, `attach` | yes | yes | yes | yes |
| `ProjectCreator`, `ProjectEditor`, `ProjectRemover` | `plan project-create`, `project-set`, `project-delete` | yes | yes | yes | yes |
| `StatusEditor` | `plan status-add`, `status-rename` | no | yes | yes | yes |
| `FieldReader`, `FieldEditor` | `field list`, `plan field-...` | yes | no | no | no |

Two more functions of `Service` are optional. `same_text` says when two texts are the same for the tracker, for example when it stores
Markdown as HTML. `check_values` refuses a value that the tracker does not take, before the plan is made.

- **One function is one request that writes.** Two of them could end half done.
- **A write that may be there is `Code::OutcomeUnknown`**: no answer, or an error of the server.
- **An id in `Move`, `IssueType` or `Relation` is yours.** The core only gives it back.

```rust,part
impl Mover for Memory {
    /// Gives one move. An issue is closed with a reason.
    fn moves(&self, ctx: &Ctx, key: &str) -> Result<Vec<Move>> {
        if self.issue(ctx, key)?.status != "open" {
            return Ok(vec![Move { id: "open".into(), name: "Open again".into(), to: "open".into(), ..Move::default() }]);
        }
        let needs = vec![Need { name: "reason".into(), label: "Reason".into() }];
        Ok(vec![Move { id: "close".into(), name: "Close".into(), to: "closed".into(), done: true, takes: vec!["reason".into()], needs }])
    }
```

## 5. Test it

Write a fake server that follows the documentation of the tracker, and give your module to `docket_core::testing::contract`. It checks
each ability that the module has: a plan writes nothing, `apply` does what the plan shows, a lost answer is not sent again, a write that
did not happen is seen, and a missing right is named before the write.

`contract` takes a function that makes a `Fixture`: your service in a known state, the same data for an account that may only read and for
one that sees nothing, and the names of an issue, a person and a status in it. The test at the end of
[testing/mod.rs](../crates/docket-core/src/testing/mod.rs) does this for `Memory`.

A fake for HTTP implements `docket_base::http::Handler`. `http::Fake` then answers without a network, and `http::LoseAnswers` loses the answers.

A fake shows what its author believes. Keep a list of what you checked with a real account.

## 6. What the core decides for you

A module does not have to repeat these checks. They explain some answers that you see in the tests.

- **A plan depends on the status, the fields that it sets, and what a rule reads.** `prepare` names these values beside the change, so
  a new write cannot forget them. Directly before the write the core computes the change again and refuses a difference.
- **After the write it reads the issue again.** A value that differs from the plan is in the result and is no error, because an
  automation can change it on purpose. When every value is still the old one, the code is `outcome_unknown`: a program that looks only at
  the exit status must not go on. When only the read after the write fails, the result has a note. An error would lead to a second
  write.
- **A value that you cannot read is not empty.** When the type in the file with the fields is wrong, the field says so, with a short
  hash.
- **A plan is tied to the rules.** It holds the version of the rules, for a file a hash of what they say. The path is not in it, so the
  same file in another folder works. Other code can give rules too: they are a trait with a version.
- **A project that the rules do not name is refused.** A typing error in a key would otherwise switch the rules off. A file that
  names no project gives only a warning.
- **A person can edit only their own comments**, also when the account may edit all of them.
- **A name needs `@`.** Text without it is an account id, so a typing error in an id never becomes a search.
- **A link has a relation and not a type.** "Blocks" does not say which issue blocks. "is blocked by" does.
- **The ids of the custom fields belong to the module** and not to the rules.

`Memory`, the small service of the tests, has other forms of keys, statuses, labels and fields than the four trackers, and no
attachments. It shows when the core expects the form of one tracker.

## 7. Use it

If your module lives in its own repository, write a small program. It makes the service and a client, as
[in the guide](guide.md#using-the-rust-library), and each command calls one function of the client.

The program `docket` works with the four modules of this repository. To add one to it, put one entry into the table in
`crates/docket/src/trackers.rs`. The questions of `docket login`, `--demo` and the profiles come from this entry.
